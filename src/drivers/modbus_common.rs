//! Shared helpers for controllable Modbus inverter drivers.

use crate::config::MqttBrokerConfig;
use crate::mqtt_helper::create_mqtt_client;
use rumqttc::{Event, Packet, QoS};
use std::sync::Arc;
use tokio::sync::Mutex;
use tokio::time::{Duration, sleep};
use tokio_util::sync::CancellationToken;

/// Spawns command listeners for a controllable inverter driver:
/// 1. An in-process `watch` channel from `PowerManager` (works even when MQTT is down/disabled).
/// 2. An MQTT subscription on `{base_topic}/{inverter_name}/command/charge_battery` for external
///    control (e.g. Home Assistant), plus Home Assistant discovery for the `charge_battery` entity.
pub async fn spawn_inverter_command_listener(
    driver_tag: &'static str,
    client_prefix: &str,
    inverter_name: String,
    mqtt_config: MqttBrokerConfig,
    requested_battery_power: Arc<Mutex<i32>>,
    cancel_token: CancellationToken,
) {
    // 1. In-process command listener (zero MQTT dependency)
    let mut rx_inproc = crate::dispatch_manager::subscribe_inverter_charge_command(&inverter_name);
    let req_inproc = requested_battery_power.clone();
    let cancel_inproc = cancel_token.clone();
    tokio::spawn(async move {
        let initial = *rx_inproc.borrow();
        if let Some(watts) = initial {
            *req_inproc.lock().await = watts;
        }
        loop {
            tokio::select! {
                _ = cancel_inproc.cancelled() => break,
                res = rx_inproc.changed() => {
                    if res.is_err() {
                        break;
                    }
                    let latest = *rx_inproc.borrow();
                    if let Some(watts) = latest {
                        *req_inproc.lock().await = watts;
                    }
                }
            }
        }
    });

    if !mqtt_config.is_enabled() {
        return;
    }

    // 2. External MQTT command listener + Home Assistant discovery
    let base_topic = mqtt_config
        .base_topic
        .clone()
        .unwrap_or_else(|| "sensors".to_string());
    let client_id = format!("{}-{}", client_prefix, inverter_name);
    let (mqtt_client, mut eventloop) = create_mqtt_client(&client_id, &mqtt_config);
    let command_topic = format!("{}/{}/command/charge_battery", base_topic, inverter_name);

    let req_mqtt = requested_battery_power;
    let inv_name_log = inverter_name.clone();
    let cancel_mqtt = cancel_token;
    let mqtt_client_clone = mqtt_client.clone();
    let command_topic_clone = command_topic.clone();

    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = cancel_mqtt.cancelled() => break,
                res = eventloop.poll() => {
                    match res {
                        Ok(Event::Incoming(Packet::ConnAck(_))) => {
                            if let Err(e) = mqtt_client_clone
                                .subscribe(&command_topic_clone, QoS::AtLeastOnce)
                                .await
                            {
                                eprintln!(
                                    "[{}] Driver [{}] failed to re-subscribe to command topic on ConnAck: {}",
                                    driver_tag, inv_name_log, e
                                );
                            }
                        }
                        Ok(Event::Incoming(Packet::Publish(publish)))
                            if publish.topic == command_topic_clone =>
                        {
                            let payload = String::from_utf8_lossy(&publish.payload);
                            if let Ok(power) = payload.trim().parse::<i32>() {
                                *req_mqtt.lock().await = power;
                            }
                        }
                        Ok(_) => {}
                        Err(e) => {
                            eprintln!(
                                "[{}] Driver [{}] MQTT eventloop error: {}",
                                driver_tag, inv_name_log, e
                            );
                            tokio::select! {
                                _ = cancel_mqtt.cancelled() => break,
                                _ = sleep(Duration::from_millis(500)) => {}
                            }
                        }
                    }
                }
            }
        }
    });

    if let Err(e) = mqtt_client
        .subscribe(&command_topic, QoS::AtLeastOnce)
        .await
    {
        eprintln!(
            "[{}] Driver [{}] failed to subscribe to command topic {}: {}",
            driver_tag, inverter_name, command_topic, e
        );
    }

    crate::mqtt_helper::publish_home_assistant_discovery(
        &mqtt_client,
        &mqtt_config,
        &inverter_name,
        "charge_battery",
        true,
    )
    .await;
}
