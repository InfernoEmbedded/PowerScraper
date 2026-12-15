use crate::config::MqttBrokerConfig;
use crate::dispatch_manager::{DriverCommand, TelemetryBatch};
use crate::mqtt_helper::create_mqtt_client;
use rumqttc::{Event, Packet, QoS};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Copy)]
struct PublishedState {
    value: f64,
    published_at: Instant,
}

/// Filters outgoing MQTT telemetry publishes using per-topic change detection,
/// metric-appropriate deadbands, two-tier minimum intervals (fast vs. slow),
/// and a periodic heartbeat refresh.
pub(crate) struct PublishFilter {
    fast_interval: Duration,
    slow_interval: Duration,
    heartbeat: Duration,
    state: HashMap<String, PublishedState>,
}

impl PublishFilter {
    pub(crate) fn new(
        fast_interval: Duration,
        slow_interval: Duration,
        heartbeat: Duration,
    ) -> Self {
        Self {
            fast_interval,
            slow_interval,
            heartbeat,
            state: HashMap::new(),
        }
    }

    pub(crate) fn is_fast_metric(device_name: &str, metric_name: &str) -> bool {
        if device_name == "aggregate" {
            return true;
        }
        matches!(
            metric_name,
            "Total system power"
                | "Phase 1 power"
                | "Phase 2 power"
                | "Phase 3 power"
                | "Battery Power"
                | "Battery Capacity"
                | "PV1 Power"
                | "PV2 Power"
                | "Inverter Power"
                | "Measured Power"
                | "Usage"
                | "Power Budget"
                | "Power Budget Average"
                | "Requested Battery Power"
                | "Grid Power"
        )
    }

    pub(crate) fn deadband_for(metric_name: &str) -> f64 {
        let m = metric_name.to_lowercase();

        // Discrete status, fault, mode, or configuration registers: publish on any exact change
        if m.contains("fault")
            || m.contains("warning")
            || m.contains("run mode")
            || m.contains("connect state")
            || m.contains("control state")
            || m.contains("language")
            || m.contains("ip method")
            || m.contains("mute")
            || m.contains("allow grid charge")
        {
            return 0.0;
        }

        // Power factor (dimensionless -1.0..1.0) - check before "power"
        if m.contains("power factor") || m.contains("power_factor") || m == "pf" {
            return 0.02;
        }

        // Frequency (Hz)
        if m.contains("frequency") || m.contains("freq") {
            return 0.05;
        }

        // Battery SoC / SoH (%)
        if m.contains("capacity")
            || m.contains("soc")
            || m.contains("soh")
            || m.contains("state of health")
        {
            return 1.0;
        }

        // Cumulative energy & charge (kWh / kvarh / VAh / Ah) - check before VA / VAr / power
        if m.contains("kwh")
            || m.contains("kvarh")
            || m.contains("varh")
            || m.contains("kvah")
            || m.contains("vah")
            || m.contains("energy")
            || m.contains("today")
            || m.contains("yield")
            || m == "ah"
            || m.ends_with(" total")
        {
            return 0.1;
        }

        // Current (A)
        if m.contains("current") || m.contains("amps") && !m.contains("volt amps") {
            return 0.1;
        }

        // Active / reactive / apparent power (W / var / VA)
        if m.contains("power")
            || m.contains("production")
            || m.contains("consumption")
            || m.contains("charging")
            || m.contains("discharging")
            || m.contains("budget")
            || m.contains("usage")
            || m.contains("demand")
            || m.contains("volt amps")
            || m.contains("var")
            || m.ends_with(" va")
        {
            return 5.0;
        }

        // Default for voltage, temperature, THD, phase angle, etc.
        0.5
    }

    pub(crate) fn should_publish(
        &mut self,
        topic: &str,
        device_name: &str,
        metric_name: &str,
        value: f64,
        now: Instant,
    ) -> bool {
        if !value.is_finite() {
            return false;
        }

        match self.state.get(topic).copied() {
            None => {
                self.state.insert(
                    topic.to_string(),
                    PublishedState {
                        value,
                        published_at: now,
                    },
                );
                true
            }
            Some(prev) => {
                let elapsed = now.saturating_duration_since(prev.published_at);
                if elapsed >= self.heartbeat {
                    self.state.insert(
                        topic.to_string(),
                        PublishedState {
                            value,
                            published_at: now,
                        },
                    );
                    return true;
                }

                let min_interval = if Self::is_fast_metric(device_name, metric_name) {
                    self.fast_interval
                } else {
                    self.slow_interval
                };
                if elapsed < min_interval {
                    return false;
                }

                let deadband = Self::deadband_for(metric_name);
                let diff = (value - prev.value).abs();
                let changed = if deadband == 0.0 {
                    diff > f64::EPSILON
                } else {
                    diff >= deadband
                };

                if changed {
                    self.state.insert(
                        topic.to_string(),
                        PublishedState {
                            value,
                            published_at: now,
                        },
                    );
                    true
                } else {
                    false
                }
            }
        }
    }
}

pub struct MQTTForwarder {
    mqtt_config: MqttBrokerConfig,
    rx_input: mpsc::Receiver<TelemetryBatch>,
    cmd_sender: mpsc::Sender<DriverCommand>,
}

impl MQTTForwarder {
    pub fn new(
        mqtt_config: MqttBrokerConfig,
        rx_input: mpsc::Receiver<TelemetryBatch>,
        cmd_sender: mpsc::Sender<DriverCommand>,
    ) -> Self {
        MQTTForwarder {
            mqtt_config,
            rx_input,
            cmd_sender,
        }
    }

    pub async fn run(mut self, cancel_token: CancellationToken) {
        let base_topic = self
            .mqtt_config
            .base_topic
            .clone()
            .unwrap_or_else(|| "sensors".to_string());
        let (client, mut eventloop) =
            create_mqtt_client("powerscraper-mqtt-forwarder", &self.mqtt_config);

        // Subscribe to command topic
        let command_wildcard = format!("{}/power_manager/command/#", base_topic);
        if let Err(e) = client.subscribe(&command_wildcard, QoS::AtLeastOnce).await {
            println!(
                "MQTT Forwarder failed to subscribe to {}: {}",
                command_wildcard, e
            );
        } else {
            println!(
                "MQTT Forwarder subscribed to command topic: {}",
                command_wildcard
            );
        }

        // Publish HA Discovery for known static metrics & entities
        let discovery_enabled = self.mqtt_config.home_assistant_discovery.unwrap_or(true);
        if discovery_enabled {
            let static_discoveries = [
                ("power_manager", "mode"),
                ("power_manager", "grid_target"),
                ("aggregate", "Total Solar Production"),
                ("aggregate", "Total Grid Power Used for Charging"),
                ("aggregate", "Total Consumption"),
                ("aggregate", "Total Charging"),
                ("aggregate", "Total Discharging"),
                ("aggregate", "Power Budget"),
                ("aggregate", "Power Budget with Charging"),
                ("aggregate", "Stored Battery Unit Cost"),
                ("aggregate", "Battery Stored Energy"),
                ("aggregate", "Total Battery SoC"),
                ("tariff", "import_price"),
                ("tariff", "export_price"),
                ("amber", "import_price"),
                ("amber", "export_price"),
                ("amber", "general_price"),
                ("amber", "feedin_price"),
            ];
            for (device, metric) in &static_discoveries {
                crate::mqtt_helper::publish_home_assistant_discovery(
                    &client,
                    &self.mqtt_config,
                    device,
                    metric,
                    false,
                )
                .await;
            }
        }

        let mut announced_metrics: HashSet<(String, String)> = HashSet::new();
        let mut publish_filter = PublishFilter::new(
            self.mqtt_config.publish_fast_interval(),
            self.mqtt_config.publish_slow_interval(),
            self.mqtt_config.publish_heartbeat(),
        );
        let mut currently_connected = false;
        let enqueue_wrapper = crate::mqtt_helper::MqttEnqueueWrapper::new();
        let _worker = enqueue_wrapper.spawn_worker(client.clone());

        loop {
            tokio::select! {
                _ = cancel_token.cancelled() => {
                    println!("MQTT Forwarder shutting down...");
                    if let Ok(mut status) = crate::web_server::get_system_status().lock() {
                        status.mqtt_connected = false;
                    }
                    break;
                }
                Some(batch) = self.rx_input.recv() => {
                    let now = Instant::now();
                    for (metric_name, val) in batch.metrics {
                        if discovery_enabled {
                            let key = (batch.device_name.clone(), metric_name.clone());
                            if announced_metrics.insert(key) {
                                crate::mqtt_helper::publish_home_assistant_discovery(
                                    &client,
                                    &self.mqtt_config,
                                    &batch.device_name,
                                    &metric_name,
                                    false,
                                )
                                .await;
                            }
                        }

                        let topic = format!("{}/{}/{}", base_topic, batch.device_name, metric_name);
                        if publish_filter.should_publish(
                            &topic,
                            &batch.device_name,
                            &metric_name,
                            val,
                            now,
                        ) {
                            let payload_str = val.to_string();
                            enqueue_wrapper.enqueue(&topic, QoS::AtMostOnce, false, payload_str);
                        }
                    }
                }
                notification = eventloop.poll() => {
                    match notification {
                        Ok(evt) => {
                            match evt {
                                Event::Incoming(Packet::ConnAck(_)) => {
                                    if !currently_connected {
                                        currently_connected = true;
                                        if let Ok(mut status) = crate::web_server::get_system_status().lock() {
                                            status.mqtt_connected = true;
                                        }
                                    }
                                    if let Err(e) = client.subscribe(&command_wildcard, QoS::AtLeastOnce).await {
                                        eprintln!("MQTT Forwarder failed to re-subscribe to {} on ConnAck: {}", command_wildcard, e);
                                    }
                                }
                                Event::Incoming(Packet::Publish(publish)) => {
                                    if !currently_connected {
                                        currently_connected = true;
                                        if let Ok(mut status) = crate::web_server::get_system_status().lock() {
                                            status.mqtt_connected = true;
                                        }
                                    }
                                    let topic = publish.topic.clone();
                                    if let Ok(payload_str) = String::from_utf8(publish.payload.to_vec()) {
                                        if topic.ends_with("/mode") {
                                            if let Err(e) = self.cmd_sender.try_send(DriverCommand::SetMode { mode: payload_str.trim().to_string() }) {
                                                eprintln!("MQTT Forwarder failed to send SetMode command: {}", e);
                                            }
                                        } else if topic.ends_with("/grid_target") {
                                            if let Ok(val) = payload_str.trim().parse::<f64>() {
                                                if val.is_finite() {
                                                    if let Err(e) = self.cmd_sender.try_send(DriverCommand::SetGridTarget { watts: val }) {
                                                        eprintln!("MQTT Forwarder failed to send SetGridTarget command: {}", e);
                                                    }
                                                } else {
                                                    eprintln!("MQTT Forwarder ignoring non-finite grid_target payload: {}", payload_str.trim());
                                                }
                                            }
                                        }
                                    }
                                }
                                _ => {
                                    if !currently_connected {
                                        currently_connected = true;
                                        if let Ok(mut status) = crate::web_server::get_system_status().lock() {
                                            status.mqtt_connected = true;
                                        }
                                    }
                                }
                            }
                        }
                        Err(_) => {
                            if currently_connected {
                                currently_connected = false;
                                if let Ok(mut status) = crate::web_server::get_system_status().lock() {
                                    status.mqtt_connected = false;
                                }
                            }
                            tokio::time::sleep(tokio::time::Duration::from_millis(500)).await;
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_publish_filter_first_publish_and_fast_deadband() {
        let mut filter = PublishFilter::new(
            Duration::from_secs(2),
            Duration::from_secs(10),
            Duration::from_secs(60),
        );
        let t0 = Instant::now();
        let topic = "sensors/MainsMeter/Total system power";

        // First value always publishes immediately
        assert!(filter.should_publish(topic, "MainsMeter", "Total system power", 1000.0, t0));

        // 1s later: even a big change is throttled by the 2s fast interval
        assert!(!filter.should_publish(
            topic,
            "MainsMeter",
            "Total system power",
            1500.0,
            t0 + Duration::from_secs(1)
        ));

        // 2s later: change of 4W is below the 5W deadband -> suppressed
        assert!(!filter.should_publish(
            topic,
            "MainsMeter",
            "Total system power",
            1004.0,
            t0 + Duration::from_secs(2)
        ));

        // 2s later: change of 5W meets deadband -> publishes
        assert!(filter.should_publish(
            topic,
            "MainsMeter",
            "Total system power",
            1005.0,
            t0 + Duration::from_secs(2)
        ));
    }

    #[test]
    fn test_publish_filter_slow_metric_and_heartbeat() {
        let mut filter = PublishFilter::new(
            Duration::from_secs(2),
            Duration::from_secs(10),
            Duration::from_secs(60),
        );
        let t0 = Instant::now();
        let topic = "sensors/solax-x1/Grid Voltage";

        // First publish
        assert!(filter.should_publish(topic, "solax-x1", "Grid Voltage", 235.0, t0));

        // 5s later (< 10s slow interval): even a 2V jump is throttled
        assert!(!filter.should_publish(
            topic,
            "solax-x1",
            "Grid Voltage",
            237.0,
            t0 + Duration::from_secs(5)
        ));

        // 10s later: 0.2V drift is below 0.5V deadband -> suppressed
        assert!(!filter.should_publish(
            topic,
            "solax-x1",
            "Grid Voltage",
            235.2,
            t0 + Duration::from_secs(10)
        ));

        // 60s later: unchanged value still publishes due to heartbeat
        assert!(filter.should_publish(
            topic,
            "solax-x1",
            "Grid Voltage",
            235.0,
            t0 + Duration::from_secs(60)
        ));

        // 70s later (10s after heartbeat): 0.6V change exceeds 0.5V deadband -> publishes
        assert!(filter.should_publish(
            topic,
            "solax-x1",
            "Grid Voltage",
            235.6,
            t0 + Duration::from_secs(70)
        ));
    }

    #[test]
    fn test_publish_filter_discrete_fault_and_non_finite() {
        let mut filter = PublishFilter::new(
            Duration::from_secs(2),
            Duration::from_secs(10),
            Duration::from_secs(60),
        );
        let t0 = Instant::now();
        let topic = "sensors/solax1/Inverter Fault";

        // Non-finite values are never published
        assert!(!filter.should_publish(topic, "solax1", "Inverter Fault", f64::NAN, t0));
        assert!(!filter.should_publish(topic, "solax1", "Inverter Fault", f64::INFINITY, t0));

        // First valid value publishes
        assert!(filter.should_publish(topic, "solax1", "Inverter Fault", 0.0, t0));

        // Unchanged after slow interval -> suppressed
        assert!(!filter.should_publish(
            topic,
            "solax1",
            "Inverter Fault",
            0.0,
            t0 + Duration::from_secs(10)
        ));

        // Exact change (0 -> 1) after slow interval -> publishes immediately
        assert!(filter.should_publish(
            topic,
            "solax1",
            "Inverter Fault",
            1.0,
            t0 + Duration::from_secs(10)
        ));
    }

    #[test]
    fn test_publish_filter_deadbands_and_fast_classification() {
        assert!(PublishFilter::is_fast_metric(
            "aggregate",
            "Total Solar Production"
        ));
        assert!(PublishFilter::is_fast_metric(
            "MainsMeter",
            "Total system power"
        ));
        assert!(PublishFilter::is_fast_metric("solax-x1", "Battery Power"));
        assert!(!PublishFilter::is_fast_metric("solax-x1", "Grid Voltage"));

        assert_eq!(PublishFilter::deadband_for("Phase 1 power factor"), 0.02);
        assert_eq!(PublishFilter::deadband_for("Grid Frequency"), 0.05);
        assert_eq!(PublishFilter::deadband_for("Battery Capacity"), 1.0);
        assert_eq!(PublishFilter::deadband_for("Total VAh"), 0.1);
        assert_eq!(PublishFilter::deadband_for("PV1 Current"), 0.1);
        assert_eq!(PublishFilter::deadband_for("Battery Power"), 5.0);
        assert_eq!(PublishFilter::deadband_for("Grid Voltage"), 0.5);
        assert_eq!(PublishFilter::deadband_for("Run Mode"), 0.0);
    }
}
