//! PowerScraper - A multithreaded application to scrape inverter metrics, manage battery power rates, and forward metrics to monitoring systems.

#![allow(
    clippy::collapsible_if,
    clippy::redundant_closure,
    clippy::neg_multiply,
    clippy::io_other_error
)]

use PowerScraper::{config, drivers, forwarders, power_manager};
use config::Config;
use tokio::signal;

/// Send a notification to systemd via the `NOTIFY_SOCKET` environment variable.
/// Supports both filesystem paths and abstract sockets (prefixed with `@`).
/// Silently does nothing if `NOTIFY_SOCKET` is not set (e.g. running outside systemd).
#[cfg(unix)]
fn systemd_notify(state: &str) {
    use std::os::unix::net::UnixDatagram;

    let socket_path = match std::env::var("NOTIFY_SOCKET") {
        Ok(p) if !p.is_empty() => p,
        _ => return, // Not running under systemd notify, silently skip
    };

    let sock = match UnixDatagram::unbound() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("systemd_notify: failed to create socket: {}", e);
            return;
        }
    };

    // Abstract sockets use a leading null byte instead of '@'
    let addr = if let Some(stripped) = socket_path.strip_prefix('@') {
        format!("\0{}", stripped)
    } else {
        socket_path.clone()
    };

    if let Err(e) = sock.send_to(state.as_bytes(), &addr) {
        eprintln!(
            "systemd_notify: failed to send '{}' to {}: {}",
            state, socket_path, e
        );
    }
}

#[cfg(not(unix))]
fn systemd_notify(_state: &str) {
    // No-op on non-Unix platforms
}

/// Wait for spawned async tasks and serial meter threads to exit within `timeout`.
async fn wait_for_handles(
    task_handles: Vec<tokio::task::JoinHandle<()>>,
    thread_handles: Vec<std::thread::JoinHandle<()>>,
    timeout: std::time::Duration,
) {
    let deadline = tokio::time::Instant::now() + timeout;

    let _ = tokio::time::timeout_at(deadline, async {
        for handle in task_handles {
            let _ = handle.await;
        }
    })
    .await;

    let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
    let thread_wait = tokio::task::spawn_blocking(move || {
        for handle in thread_handles {
            let _ = handle.join();
        }
    });
    let _ = tokio::time::timeout(remaining, thread_wait).await;
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("Starting PowerScraper (v{})...", env!("CARGO_PKG_VERSION"));

    let db_path = "config.db".to_string();

    // Initialize dedicated background SQLite writer thread
    if let Err(e) = PowerScraper::database::init_db_writer(db_path.clone()) {
        eprintln!("Failed to initialize background DB writer: {}", e);
    } else {
        println!("Background DB writer initialized successfully.");
    }

    // Check for CSV import CLI subcommand
    let args: Vec<String> = std::env::args().collect();
    if args.len() > 1 && (args[1] == "import-csv" || args[1] == "import") {
        if args.len() < 3 {
            eprintln!("Usage: {} import-csv <csv_file_path>", args[0]);
            std::process::exit(1);
        }
        let csv_path = &args[2];
        if let Err(e) = PowerScraper::csv_importer::run_csv_import(&db_path, csv_path) {
            eprintln!("Error during CSV import: {}", e);
            std::process::exit(1);
        }
        println!("Import completed successfully.");
        std::process::exit(0);
    }

    // Create channel for reload trigger
    let (reload_tx, mut reload_rx) = tokio::sync::mpsc::channel::<()>(1);

    // Create top-level cancellation token for web server
    let web_cancel_token = tokio_util::sync::CancellationToken::new();

    // Spawn Web server on dedicated thread
    let db_path_clone = db_path.clone();
    let web_cancel_clone = web_cancel_token.clone();
    let web_handle = tokio::spawn(async move {
        PowerScraper::web_server::run_web_server(reload_tx, db_path_clone, web_cancel_clone).await;
    });

    // Spawn watchdog task to detect MainsMeter freezes and restart process
    let db_path_wd = db_path.clone();
    tokio::spawn(async move {
        println!("Spawning watchdog task...");
        let start_time = std::time::Instant::now();
        loop {
            tokio::time::sleep(tokio::time::Duration::from_secs(30)).await;

            // Load config to check if a source is configured
            if let Ok(cfg) = Config::load_from_db(&db_path_wd) {
                if let Some(source) = cfg
                    .battery_control
                    .as_ref()
                    .and_then(|bc| bc.source.as_ref())
                {
                    let mut custom_timeout = None;
                    if let Some(ref sdm) = cfg.sdm630_modbus_v2 {
                        for port in &sdm.ports {
                            if &port.replace("/dev/tty", "") == source {
                                custom_timeout = sdm.watchdog_timeout;
                            }
                        }
                    }
                    if custom_timeout.is_none() {
                        if let Some(ref dtsu) = cfg.dtsu666 {
                            for port in &dtsu.ports {
                                if &port.replace("/dev/tty", "") == source {
                                    custom_timeout = dtsu.watchdog_timeout;
                                }
                            }
                        }
                    }
                    if custom_timeout.is_none() {
                        if let Some(ref mqtt) = cfg.mqtt_power_meter {
                            if let Some(device) = mqtt.meter_devices.get(source) {
                                custom_timeout = device.watchdog_timeout;
                            }
                        }
                    }

                    let timeout_limit = custom_timeout.unwrap_or(180);
                    let startup_limit = custom_timeout.unwrap_or(300);

                    let last_update = {
                        if let Ok(status) = PowerScraper::web_server::get_system_status().lock() {
                            status.meter_last_updated
                        } else {
                            None
                        }
                    };

                    let now_secs = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs();

                    match last_update {
                        Some(ts) => {
                            if now_secs > ts && now_secs - ts > timeout_limit {
                                eprintln!(
                                    "WATCHDOG: MainsMeter has not updated for {} seconds. Exiting for systemd restart...",
                                    now_secs - ts
                                );
                                std::process::exit(1);
                            }
                            // Telemetry is healthy — ping the systemd watchdog
                            systemd_notify("WATCHDOG=1");
                        }
                        None => {
                            if start_time.elapsed()
                                > tokio::time::Duration::from_secs(startup_limit)
                            {
                                eprintln!(
                                    "WATCHDOG: MainsMeter has failed to update since startup ({} seconds ago). Exiting for systemd restart...",
                                    startup_limit
                                );
                                std::process::exit(1);
                            }
                            // Still in startup grace period — ping watchdog to prevent premature kill
                            systemd_notify("WATCHDOG=1");
                        }
                    }
                }
            }
        }
    });

    loop {
        // Load configuration from database
        let config = match Config::load_from_db(&db_path) {
            Ok(cfg) => cfg,
            Err(e) => {
                println!("Error loading configuration from database: {}", e);
                // Sleep before retry to prevent busy looping
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                continue;
            }
        };

        let mqtt_config = match config.mqtt {
            Some(ref cfg) => cfg.clone(),
            None => {
                println!(
                    "Warning: [MQTT] section not found in configuration. Defaulting to disabled local broker at 127.0.0.1."
                );
                config::MqttBrokerConfig {
                    enabled: Some(false),
                    broker: "127.0.0.1".to_string(),
                    port: Some(1883),
                    base_topic: Some("sensors".to_string()),
                    username: None,
                    password: None,
                    home_assistant_discovery: Some(true),
                    home_assistant_prefix: Some("homeassistant".to_string()),
                    ..Default::default()
                }
            }
        };

        // Create cancellation token for this round of tasks
        let cancel_token = tokio_util::sync::CancellationToken::new();
        let mut task_handles: Vec<tokio::task::JoinHandle<()>> = Vec::new();
        let mut thread_handles: Vec<std::thread::JoinHandle<()>> = Vec::new();

        println!("Spawning background drivers and manager tasks...");
        systemd_notify("READY=1");

        // 1. Data Source Telemetry Output Queue (drivers -> DispatchManager)
        let (tx_driver_telemetry, rx_driver_telemetry) =
            tokio::sync::mpsc::channel::<PowerScraper::dispatch_manager::TelemetryBatch>(4096);

        // 2. Command Queue (MQTT Forwarder -> PowerManager)
        let (tx_command, rx_command) =
            tokio::sync::mpsc::channel::<PowerScraper::dispatch_manager::DriverCommand>(1024);

        // 3. PowerManager Input Queue (DispatchManager -> PowerManager)
        let (tx_power_manager, rx_power_manager) =
            tokio::sync::mpsc::channel::<PowerScraper::dispatch_manager::TelemetryBatch>(2048);

        // 4. Forwarder Input Queues
        let mut forwarder_senders = Vec::new();

        // 4a. MQTT Forwarder
        if mqtt_config.is_enabled() {
            let (tx_mqtt, rx_mqtt) =
                tokio::sync::mpsc::channel::<PowerScraper::dispatch_manager::TelemetryBatch>(4096);
            forwarder_senders.push(tx_mqtt);
            let mqtt_fwd =
                forwarders::MQTTForwarder::new(mqtt_config.clone(), rx_mqtt, tx_command.clone());
            let cancel_mqtt = cancel_token.clone();
            task_handles.push(tokio::spawn(async move {
                mqtt_fwd.run(cancel_mqtt).await;
            }));
        }

        // 4b. EmonCMS Forwarder
        if let Some(ref emon_cfg) = config.emoncms {
            let (tx_emon, rx_emon) =
                tokio::sync::mpsc::channel::<PowerScraper::dispatch_manager::TelemetryBatch>(4096);
            forwarder_senders.push(tx_emon);
            let emon_fwd = forwarders::EmonCMSForwarder::new(emon_cfg.clone(), rx_emon);
            let cancel_emon = cancel_token.clone();
            task_handles.push(tokio::spawn(async move {
                emon_fwd.run(cancel_emon).await;
            }));
        }

        // 4c. InfluxDB Forwarder
        if let Some(ref influx_cfg) = config.influx {
            let (tx_influx, rx_influx) =
                tokio::sync::mpsc::channel::<PowerScraper::dispatch_manager::TelemetryBatch>(4096);
            forwarder_senders.push(tx_influx);
            let influx_fwd = forwarders::InfluxForwarder::new(influx_cfg.clone(), rx_influx);
            let cancel_influx = cancel_token.clone();
            task_handles.push(tokio::spawn(async move {
                influx_fwd.run(cancel_influx).await;
            }));
        }

        // 5. Spawn DispatchManager
        let dispatch_mgr = PowerScraper::dispatch_manager::DispatchManager::new(
            rx_driver_telemetry,
            forwarder_senders,
            tx_power_manager,
        );
        let cancel_dispatch = cancel_token.clone();
        task_handles.push(tokio::spawn(async move {
            dispatch_mgr.run(cancel_dispatch).await;
        }));

        // 6. Spawn Solax Wifi Drivers
        if let Some(ref wifi_cfg) = config.solax_wifi {
            println!("Spawning Solax Wifi Drivers...");
            for host in &wifi_cfg.inverters {
                let host_clone = host.clone();
                let cfg_clone = wifi_cfg.clone();
                let mqtt_clone = mqtt_config.clone();
                let tx_telemetry = tx_driver_telemetry.clone();
                let cancel_clone = cancel_token.clone();
                task_handles.push(tokio::spawn(async move {
                    drivers::solax_wifi::run_solax_wifi_driver(
                        host_clone,
                        cfg_clone,
                        mqtt_clone,
                        tx_telemetry,
                        cancel_clone,
                    )
                    .await;
                }));
            }
        }

        // 7. Spawn Solax Modbus TCP Drivers
        if let Some(ref modbus_cfg) = config.solax_modbus {
            println!("Spawning Solax Modbus TCP Drivers...");
            let hostnames = modbus_cfg.hostnames.clone().unwrap_or_default();
            for (idx, inverter) in modbus_cfg.inverters.iter().enumerate() {
                let hostname = if idx < hostnames.len() {
                    hostnames[idx].clone()
                } else {
                    format!("{}:502", inverter)
                };
                let inv_clone = inverter.clone();
                let cfg_clone = modbus_cfg.clone();
                let mqtt_clone = mqtt_config.clone();
                let tx_telemetry = tx_driver_telemetry.clone();
                let cancel_clone = cancel_token.clone();
                task_handles.push(tokio::spawn(async move {
                    drivers::solax_modbus::run_solax_modbus_driver(
                        inv_clone,
                        hostname,
                        cfg_clone,
                        mqtt_clone,
                        tx_telemetry,
                        cancel_clone,
                    )
                    .await;
                }));
            }
        }

        // 8. Spawn Solax G4 Modbus TCP Drivers
        if let Some(ref g4_cfg) = config.solax_g4_modbus {
            println!("Spawning Solax G4 Modbus TCP Drivers...");
            let hostnames = g4_cfg.hostnames.clone().unwrap_or_default();
            for (idx, inverter) in g4_cfg.inverters.iter().enumerate() {
                let hostname = if idx < hostnames.len() {
                    hostnames[idx].clone()
                } else {
                    format!("{}:502", inverter)
                };
                let inv_clone = inverter.clone();
                let cfg_clone = g4_cfg.clone();
                let mqtt_clone = mqtt_config.clone();
                let tx_telemetry = tx_driver_telemetry.clone();
                let cancel_clone = cancel_token.clone();
                task_handles.push(tokio::spawn(async move {
                    drivers::solax_g4::run_solax_g4_driver(
                        inv_clone,
                        hostname,
                        cfg_clone,
                        mqtt_clone,
                        tx_telemetry,
                        cancel_clone,
                    )
                    .await;
                }));
            }
        }

        // 9. Spawn Solax G3 Modbus TCP Drivers
        if let Some(ref g3_cfg) = config.solax_g3_modbus {
            println!("Spawning Solax G3 Modbus TCP Drivers...");
            let hostnames = g3_cfg.hostnames.clone().unwrap_or_default();
            for (idx, inverter) in g3_cfg.inverters.iter().enumerate() {
                let hostname = if idx < hostnames.len() {
                    hostnames[idx].clone()
                } else {
                    format!("{}:502", inverter)
                };
                let inv_clone = inverter.clone();
                let cfg_clone = g3_cfg.clone();
                let mqtt_clone = mqtt_config.clone();
                let tx_telemetry = tx_driver_telemetry.clone();
                let cancel_clone = cancel_token.clone();
                task_handles.push(tokio::spawn(async move {
                    drivers::solax_g3::run_solax_g3_driver(
                        inv_clone,
                        hostname,
                        cfg_clone,
                        mqtt_clone,
                        tx_telemetry,
                        cancel_clone,
                    )
                    .await;
                }));
            }
        }

        // 9b. Spawn FoxESS Modbus Drivers
        if let Some(ref fox_cfg) = config.foxess_modbus {
            println!("Spawning FoxESS Modbus Drivers...");
            let hostnames = fox_cfg.hostnames.clone().unwrap_or_default();
            for (idx, inverter) in fox_cfg.inverters.iter().enumerate() {
                let hostname = if idx < hostnames.len() {
                    hostnames[idx].clone()
                } else {
                    format!("{}:502", inverter)
                };
                let inv_clone = inverter.clone();
                let cfg_clone = fox_cfg.clone();
                let mqtt_clone = mqtt_config.clone();
                let tx_telemetry = tx_driver_telemetry.clone();
                let cancel_clone = cancel_token.clone();
                task_handles.push(tokio::spawn(async move {
                    drivers::foxess_modbus::run_foxess_modbus_driver(
                        inv_clone,
                        hostname,
                        cfg_clone,
                        mqtt_clone,
                        tx_telemetry,
                        cancel_clone,
                    )
                    .await;
                }));
            }
        }

        // 10. Spawn SDM630 Serial Modbus RTU Meters
        if let Some(ref sdm_cfg) = config.sdm630_modbus_v2 {
            println!("Spawning SDM630 Meter Drivers on dedicated realtime threads...");
            for port in &sdm_cfg.ports {
                let port_clone = port.clone();
                let cfg_clone = sdm_cfg.clone();
                let tx_telemetry = tx_driver_telemetry.clone();
                let cancel_clone = cancel_token.clone();
                let device_name = port_clone.replace("/dev/tty", "");

                thread_handles.push(
                    std::thread::Builder::new()
                        .name(format!("sdm630-{}", device_name))
                        .spawn(move || {
                            let rt = tokio::runtime::Builder::new_current_thread()
                                .enable_all()
                                .build()
                                .unwrap();

                            rt.block_on(async {
                                drivers::sdm630::run_sdm630_driver(
                                    port_clone,
                                    cfg_clone,
                                    tx_telemetry,
                                    cancel_clone,
                                )
                                .await;
                            });
                        })
                        .expect("Failed to spawn SDM630 driver thread"),
                );
            }
        }

        // 11. Spawn DTSU666 Serial Modbus RTU Meters
        if let Some(ref dtsu_cfg) = config.dtsu666 {
            println!("Spawning DTSU666 Meter Drivers on dedicated realtime threads...");
            for port in &dtsu_cfg.ports {
                let port_clone = port.clone();
                let cfg_clone = dtsu_cfg.clone();
                let tx_telemetry = tx_driver_telemetry.clone();
                let cancel_clone = cancel_token.clone();
                let device_name = port_clone.replace("/dev/tty", "");

                thread_handles.push(
                    std::thread::Builder::new()
                        .name(format!("dtsu666-{}", device_name))
                        .spawn(move || {
                            let rt = tokio::runtime::Builder::new_current_thread()
                                .enable_all()
                                .build()
                                .unwrap();

                            rt.block_on(async {
                                drivers::dtsu666::run_dtsu666_driver(
                                    port_clone,
                                    cfg_clone,
                                    tx_telemetry,
                                    cancel_clone,
                                )
                                .await;
                            });
                        })
                        .expect("Failed to spawn DTSU666 driver thread"),
                );
            }
        }

        // 12. Spawn MQTT Custom Power Meters
        if let Some(ref mqtt_meter_cfg) = config.mqtt_power_meter {
            println!("Spawning MQTT Meter Bridge Drivers...");
            for name in &mqtt_meter_cfg.meters {
                if let Some(dev_cfg) = mqtt_meter_cfg.meter_devices.get(name) {
                    let name_clone = name.clone();
                    let dev_cfg_clone = dev_cfg.clone();
                    let mqtt_clone = mqtt_config.clone();
                    let tx_telemetry = tx_driver_telemetry.clone();
                    let cancel_clone = cancel_token.clone();
                    task_handles.push(tokio::spawn(async move {
                        drivers::mqtt_meter::run_mqtt_meter_driver(
                            name_clone,
                            dev_cfg_clone,
                            mqtt_clone,
                            tx_telemetry,
                            cancel_clone,
                        )
                        .await;
                    }));
                }
            }
        }

        // 13. Spawn MQTT Inverters
        if let Some(ref mqtt_inv_cfg) = config.mqtt_inverter {
            println!("Spawning MQTT Inverter Drivers...");
            for name in &mqtt_inv_cfg.inverters {
                if let Some(dev_cfg) = mqtt_inv_cfg.inverter_devices.get(name) {
                    let name_clone = name.clone();
                    let dev_cfg_clone = dev_cfg.clone();
                    let mqtt_clone = mqtt_config.clone();
                    let tx_telemetry = tx_driver_telemetry.clone();
                    let cancel_clone = cancel_token.clone();
                    task_handles.push(tokio::spawn(async move {
                        drivers::mqtt_inverter::run_mqtt_inverter_driver(
                            name_clone,
                            dev_cfg_clone,
                            mqtt_clone,
                            tx_telemetry,
                            cancel_clone,
                        )
                        .await;
                    }));
                }
            }
        }

        // 14. Spawn Power Manager (Solax-BatteryControl)
        if let Some(ref battery_cfg) = config.battery_control {
            println!("Spawning Power Manager (Battery Control)...");
            let cfg_clone = battery_cfg.clone();
            let mqtt_cfg_clone = mqtt_config.clone();
            let cancel_pm = cancel_token.clone();
            let db_path_pm = db_path.clone();
            let tx_dispatch_agg = tx_driver_telemetry.clone();
            task_handles.push(tokio::spawn(async move {
                power_manager::run_power_manager_queue_task(
                    cfg_clone,
                    mqtt_cfg_clone,
                    rx_power_manager,
                    rx_command,
                    tx_dispatch_agg,
                    cancel_pm,
                    db_path_pm,
                )
                .await;
            }));
        }

        // Wait until reload signal or Ctrl-C shutdown
        tokio::select! {
            res = reload_rx.recv() => {
                if res.is_some() {
                    println!("Reload signal received. Canceling old drivers and reloading config...");
                    cancel_token.cancel();
                    wait_for_handles(task_handles, thread_handles, std::time::Duration::from_secs(3)).await;
                } else {
                    println!("Reload channel closed.");
                    tokio::time::sleep(std::time::Duration::from_secs(99999999)).await;
                }
            }
            _ = signal::ctrl_c() => {
                println!("Shutdown signal (Ctrl-C) received. Exiting...");
                systemd_notify("STOPPING=1");
                web_cancel_token.cancel();
                cancel_token.cancel();
                task_handles.push(web_handle);
                wait_for_handles(task_handles, thread_handles, std::time::Duration::from_secs(3)).await;
                break;
            }
            _ = async {
                #[cfg(unix)]
                {
                    match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
                        Ok(mut sig) => {
                            sig.recv().await;
                        }
                        Err(e) => {
                            eprintln!("Failed to install SIGTERM handler: {}", e);
                            std::future::pending::<()>().await;
                        }
                    }
                }
                #[cfg(not(unix))]
                {
                    tokio::time::sleep(std::time::Duration::from_secs(999999)).await;
                }
            } => {
                println!("Shutdown signal (SIGTERM) received. Exiting...");
                systemd_notify("STOPPING=1");
                web_cancel_token.cancel();
                cancel_token.cancel();
                task_handles.push(web_handle);
                wait_for_handles(task_handles, thread_handles, std::time::Duration::from_secs(3)).await;
                break;
            }
        }
    }

    PowerScraper::database::flush_pending_history_to_db(&db_path, None);
    Ok(())
}
