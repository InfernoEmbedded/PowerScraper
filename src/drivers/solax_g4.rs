use crate::config::{MqttBrokerConfig, SolaxG4ModbusConfig};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use tokio::sync::Mutex;
use tokio::time::{Duration, sleep};
use tokio_modbus::client::{Context, Reader, Writer};
use tokio_modbus::prelude::*;
use tokio_util::sync::CancellationToken;

async fn resolve_address(host: &str) -> std::io::Result<std::net::SocketAddr> {
    let mut addrs = tokio::net::lookup_host(host).await?;
    if let Some(addr) = addrs.next() {
        Ok(addr)
    } else {
        Err(std::io::Error::new(
            std::io::ErrorKind::AddrNotAvailable,
            format!("Could not resolve address: {}", host),
        ))
    }
}

async fn io_with_timeout<F, T>(
    io_timeout: Duration,
    cancel_token: &CancellationToken,
    fut: F,
) -> std::io::Result<T>
where
    F: std::future::Future<Output = std::io::Result<T>>,
{
    tokio::select! {
        _ = cancel_token.cancelled() => Err(std::io::Error::new(
            std::io::ErrorKind::Interrupted,
            "Cancelled",
        )),
        res = tokio::time::timeout(io_timeout, fut) => match res {
            Ok(inner) => inner,
            Err(_) => Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "Operation timed out",
            )),
        },
    }
}

pub async fn run_solax_g4_driver(
    inverter_name: String,
    hostname: String,
    config: SolaxG4ModbusConfig,
    mqtt_config: MqttBrokerConfig,
    tx_telemetry: tokio::sync::mpsc::Sender<crate::dispatch_manager::TelemetryBatch>,
    cancel_token: CancellationToken,
) {
    let ctx_opt: Arc<Mutex<Option<Context>>> = Arc::new(Mutex::new(None));
    let requested_battery_power = Arc::new(Mutex::new(0i32));

    let io_timeout = if config.timeout.is_finite() && config.timeout > 0.0 {
        Duration::from_secs_f64(config.timeout)
    } else {
        eprintln!(
            "[SolaxG4 Log] Driver [{}] invalid timeout {}, falling back to 5.0s",
            inverter_name, config.timeout
        );
        Duration::from_secs_f64(5.0)
    };

    // Handle handshake if installer_password is configured
    if let Some(password) = config.installer_password {
        let mut lock = ctx_opt.lock().await;
        match io_with_timeout(io_timeout, &cancel_token, resolve_address(&hostname)).await {
            Ok(addr) => {
                match io_with_timeout(io_timeout, &cancel_token, tcp::connect(addr)).await {
                    Ok(mut ctx) => {
                        // Address 0x0000 is UnlockPassword in G4
                        if let Err(e) = io_with_timeout(
                            io_timeout,
                            &cancel_token,
                            ctx.write_single_register(0x0000, password),
                        )
                        .await
                        {
                            eprintln!(
                                "[SolaxG4 Log] Driver [{}] handshake unlock write (0x0000) failed: {}",
                                inverter_name, e
                            );
                        }
                        *lock = Some(ctx);
                    }
                    Err(e) => {
                        eprintln!(
                            "[SolaxG4 Log] Driver [{}] handshake connect failed: {}",
                            inverter_name, e
                        );
                    }
                }
            }
            Err(e) => {
                eprintln!(
                    "[SolaxG4 Log] Driver [{}] handshake resolve failed: {}",
                    inverter_name, e
                );
            }
        }
    }

    crate::drivers::modbus_common::spawn_inverter_command_listener(
        "SolaxG4 Log",
        "powerscraper-g4",
        inverter_name.clone(),
        mqtt_config,
        requested_battery_power.clone(),
        cancel_token.clone(),
    )
    .await;

    // Main poll loop
    let mut power_budgets = VecDeque::new();
    let avg_samples = config.power_budget_avg_samples.unwrap_or(30);
    let poll_interval = if config.poll_period.is_finite() && config.poll_period > 0.0 {
        Duration::from_secs_f64(config.poll_period)
    } else {
        eprintln!(
            "[SolaxG4 Log] Driver [{}] invalid poll_period {}, falling back to 1.0s",
            inverter_name, config.poll_period
        );
        Duration::from_secs_f64(1.0)
    };
    let mut consecutive_errors = 0u32;
    let mut last_written_power: Option<i32> = None;
    let mut last_write_time: Option<std::time::Instant> = None;

    loop {
        if cancel_token.is_cancelled() {
            break;
        }
        let req_power = *requested_battery_power.lock().await;

        let read_res = {
            let mut lock = ctx_opt.lock().await;
            if lock.is_none() {
                match io_with_timeout(io_timeout, &cancel_token, resolve_address(&hostname)).await {
                    Ok(addr) => {
                        match io_with_timeout(io_timeout, &cancel_token, tcp::connect(addr)).await {
                            Ok(ctx) => {
                                *lock = Some(ctx);
                                consecutive_errors = 0;
                            }
                            Err(e) => {
                                println!("Driver [{}] failed to connect: {}", inverter_name, e);
                            }
                        }
                    }
                    Err(e) => {
                        println!("Driver [{}] failed to resolve: {}", inverter_name, e);
                    }
                }
            }
            if let Some(ref mut ctx) = *lock {
                while let Some((reg, val)) =
                    crate::web_server::pop_pending_modbus_write(&inverter_name)
                {
                    let pwd = config.installer_password.unwrap_or(2014);
                    if let Err(e) = io_with_timeout(
                        io_timeout,
                        &cancel_token,
                        ctx.write_single_register(0x0000, pwd),
                    )
                    .await
                    {
                        eprintln!(
                            "[SolaxG4 Log] Driver [{}] manual write unlock (0x0000) failed: {}",
                            inverter_name, e
                        );
                    }
                    tokio::select! {
                        _ = cancel_token.cancelled() => break,
                        _ = sleep(Duration::from_millis(50)) => {}
                    }
                    if let Err(e) = io_with_timeout(
                        io_timeout,
                        &cancel_token,
                        ctx.write_single_register(reg, val),
                    )
                    .await
                    {
                        eprintln!(
                            "[SolaxG4 Log] Driver [{}] manual write ({:#06x}, {}) failed: {}",
                            inverter_name, reg, val, e
                        );
                    } else {
                        println!(
                            "[SolaxG4 Log] Driver [{}] manual write ({:#06x}, {}) succeeded",
                            inverter_name, reg, val
                        );
                    }
                }

                let needs_update = match (last_written_power, last_write_time) {
                    (Some(lp), Some(lt)) => {
                        lp != req_power || lt.elapsed() >= Duration::from_secs(10)
                    }
                    _ => true,
                };

                let mut reset_connection = false;
                if needs_update && !cancel_token.is_cancelled() {
                    if req_power != 0 {
                        // 1. Write 1 to ModbusPowerControl (0x007C) to enable remote control
                        // 2. Write 1 to TargetSetType (0x007D) to activate power setpoint
                        // 3. Write 30s to RemoteCtrlTimeOut (0x0088)
                        for &(reg, val) in &[(0x007C, 1u16), (0x007D, 1u16), (0x0088, 30u16)] {
                            if let Err(e) = io_with_timeout(
                                io_timeout,
                                &cancel_token,
                                ctx.write_single_register(reg, val),
                            )
                            .await
                            {
                                eprintln!(
                                    "[SolaxG4 Log] Driver [{}] write_single_register(0x{:04X}, {}) failed: {}",
                                    inverter_name, reg, val, e
                                );
                                reset_connection = true;
                                break;
                            }
                        }
                        if !reset_connection {
                            // 4. Write requested power as int32 LSB at 0x007E, MSB at 0x007F (Positive = charge, Negative = discharge)
                            let low_word = (req_power & 0xFFFF) as u16;
                            let high_word = ((req_power >> 16) & 0xFFFF) as u16;
                            if let Err(e) = io_with_timeout(
                                io_timeout,
                                &cancel_token,
                                ctx.write_multiple_registers(0x007E, &[low_word, high_word]),
                            )
                            .await
                            {
                                eprintln!(
                                    "[SolaxG4 Log] Driver [{}] write_multiple_registers(0x007E, [{}, {}]) failed: {}",
                                    inverter_name, low_word, high_word, e
                                );
                                reset_connection = true;
                            }
                        }
                    } else {
                        // If power is 0, reset targets and return to standard self-use
                        if let Err(e) = io_with_timeout(
                            io_timeout,
                            &cancel_token,
                            ctx.write_multiple_registers(0x007E, &[0u16, 0u16]),
                        )
                        .await
                        {
                            eprintln!(
                                "[SolaxG4 Log] Driver [{}] write_multiple_registers(0x007E, [0, 0]) failed: {}",
                                inverter_name, e
                            );
                            reset_connection = true;
                        }
                        if !reset_connection {
                            if let Err(e) = io_with_timeout(
                                io_timeout,
                                &cancel_token,
                                ctx.write_single_register(0x007C, 0),
                            )
                            .await
                            {
                                eprintln!(
                                    "[SolaxG4 Log] Driver [{}] write_single_register(0x007C, 0) failed: {}",
                                    inverter_name, e
                                );
                                reset_connection = true;
                            }
                        }
                    }

                    if !reset_connection {
                        last_written_power = Some(req_power);
                        last_write_time = Some(std::time::Instant::now());
                    }
                }

                if reset_connection {
                    *lock = None;
                    Err(std::io::Error::new(
                        std::io::ErrorKind::ConnectionReset,
                        "Failed to write Modbus registers",
                    ))
                } else {
                    match io_with_timeout(
                        io_timeout,
                        &cancel_token,
                        ctx.read_input_registers(0, 0x72),
                    )
                    .await
                    {
                        Ok(regs) => {
                            consecutive_errors = 0;
                            Ok(regs)
                        }
                        Err(e) => {
                            consecutive_errors += 1;
                            if consecutive_errors >= 3 {
                                *lock = None; // Reset on 3 consecutive failures
                            }
                            Err(e)
                        }
                    }
                }
            } else {
                Err(std::io::Error::new(
                    std::io::ErrorKind::NotConnected,
                    "Not connected",
                ))
            }
        };

        match read_res {
            Ok(registers) => {
                if registers.len() >= 0x72 {
                    let mut vals = parse_solax_registers(&registers, req_power);

                    // Update global status for dashboard
                    let bat_cap = vals
                        .get("Battery Capacity")
                        .and_then(|v| v.parse::<u8>().ok())
                        .unwrap_or(0);
                    let bat_pow = vals
                        .get("Battery Power")
                        .and_then(|v| v.parse::<i32>().ok())
                        .unwrap_or(0);
                    let pv1 = vals
                        .get("PV1 Power")
                        .and_then(|v| v.parse::<u32>().ok())
                        .unwrap_or(0);
                    let pv2 = vals
                        .get("PV2 Power")
                        .and_then(|v| v.parse::<u32>().ok())
                        .unwrap_or(0);
                    let run_mode = vals
                        .get("Run Mode")
                        .and_then(|v| v.parse::<u32>().ok())
                        .unwrap_or(0);

                    if let Ok(mut status) = crate::web_server::get_system_status().lock() {
                        let inv = status.inverters.entry(inverter_name.clone()).or_default();
                        inv.battery_capacity = bat_cap;
                        inv.battery_power = bat_pow;
                        inv.pv_power = pv1 + pv2;
                        inv.run_mode = run_mode;
                        inv.raw_metrics = vals.clone();
                        inv.driver_type = Some("Solax-G4-Modbus".to_string());
                        inv.last_updated = Some(
                            std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_secs(),
                        );
                    }

                    // Add power budget average calculation
                    if let Some(pb_str) = vals.get("Power Budget") {
                        if let Ok(pb) = pb_str.parse::<i32>() {
                            power_budgets.push_back(pb);
                            if power_budgets.len() > avg_samples {
                                power_budgets.pop_front();
                            }
                            let avg: i32 =
                                power_budgets.iter().sum::<i32>() / power_budgets.len() as i32;
                            vals.insert("Power Budget Average".to_string(), avg.to_string());
                        }
                    }

                    let mut numeric_metrics = std::collections::HashMap::new();
                    for (metric, val_str) in &vals {
                        if let Ok(num) = val_str.parse::<f64>() {
                            numeric_metrics.insert(metric.clone(), num);
                        }
                    }
                    if !numeric_metrics.is_empty() {
                        let batch = crate::dispatch_manager::TelemetryBatch {
                            device_name: inverter_name.clone(),
                            timestamp: chrono::Utc::now().timestamp(),
                            metrics: numeric_metrics,
                        };
                        if let Err(e) = tx_telemetry.try_send(batch) {
                            eprintln!(
                                "[SolaxG4 Log] Driver [{}] failed to send telemetry batch: {}",
                                inverter_name, e
                            );
                        }
                    }
                }
            }
            Err(e) => {
                println!("Driver [{}] failed to poll registers: {}", inverter_name, e);
            }
        }

        tokio::select! {
            _ = cancel_token.cancelled() => break,
            _ = sleep(poll_interval) => {}
        }
    }
}

fn parse_solax_registers(
    registers: &[u16],
    requested_battery_power: i32,
) -> HashMap<String, String> {
    let mut vals = HashMap::new();

    let unsigned16 = |addr: usize| -> u32 { registers[addr] as u32 };
    let signed16 = |addr: usize| -> i32 { registers[addr] as i16 as i32 };

    let unsigned32 = |addr: usize| -> u32 {
        let low = registers[addr] as u32;
        let high = registers[addr + 1] as u32;
        low | (high << 16)
    };

    let signed32 = |addr: usize| -> i32 { unsigned32(addr) as i32 };

    vals.insert(
        "Requested Battery Power".to_string(),
        requested_battery_power.to_string(),
    );
    vals.insert(
        "Grid Voltage".to_string(),
        format!("{:.1}", unsigned16(0x00) as f64 / 10.0),
    );
    vals.insert(
        "Grid Current".to_string(),
        format!("{:.1}", signed16(0x01) as f64 / 10.0),
    );
    vals.insert("Inverter Power".to_string(), signed16(0x02).to_string());
    vals.insert(
        "PV1 Voltage".to_string(),
        format!("{:.1}", unsigned16(0x03) as f64 / 10.0),
    );
    vals.insert(
        "PV2 Voltage".to_string(),
        format!("{:.1}", unsigned16(0x04) as f64 / 10.0),
    );
    vals.insert(
        "PV1 Current".to_string(),
        format!("{:.1}", unsigned16(0x05) as f64 / 10.0),
    );
    vals.insert(
        "PV2 Current".to_string(),
        format!("{:.1}", unsigned16(0x06) as f64 / 10.0),
    );
    vals.insert(
        "Grid Frequency".to_string(),
        format!("{:.2}", unsigned16(0x07) as f64 / 100.0),
    );
    vals.insert("Inner Temp".to_string(), signed16(0x08).to_string());
    vals.insert("Run Mode".to_string(), unsigned16(0x09).to_string());
    vals.insert("PV1 Power".to_string(), unsigned16(0x0a).to_string());
    vals.insert("PV2 Power".to_string(), unsigned16(0x0b).to_string());
    vals.insert(
        "Battery Voltage".to_string(),
        format!("{:.2}", signed16(0x14) as f64 / 100.0),
    );
    vals.insert(
        "Battery Current".to_string(),
        format!("{:.2}", signed16(0x15) as f64 / 100.0),
    );
    vals.insert("Battery Power".to_string(), (-signed16(0x16)).to_string());
    vals.insert(
        "Charger Board Temperature".to_string(),
        signed16(0x17).to_string(),
    );
    vals.insert(
        "Charger Battery Temperature".to_string(),
        signed16(0x18).to_string(),
    );
    vals.insert(
        "Charger Boost Temperature".to_string(),
        signed16(0x19).to_string(),
    );
    vals.insert("Battery Capacity".to_string(), unsigned16(0x1C).to_string());
    vals.insert(
        "Battery Energy Discharged".to_string(),
        format!("{:.1}", unsigned32(0x1D) as f64 / 10.0),
    );
    vals.insert("BMS Warning".to_string(), unsigned16(0x1F).to_string());
    vals.insert(
        "Battery Energy Charged".to_string(),
        format!("{:.1}", unsigned32(0x20) as f64 / 10.0),
    );
    vals.insert(
        "Battery State of Health".to_string(),
        unsigned16(0x23).to_string(),
    );
    vals.insert("Inverter Fault".to_string(), unsigned32(0x40).to_string());
    vals.insert("Charger Fault".to_string(), unsigned16(0x42).to_string());
    vals.insert("Manager Fault".to_string(), unsigned16(0x43).to_string());

    let measured_power = signed32(0x46);
    vals.insert("Measured Power".to_string(), measured_power.to_string());
    vals.insert(
        "Feed In Energy".to_string(),
        format!("{:.2}", unsigned32(0x48) as f64 / 100.0),
    );
    vals.insert(
        "Consumed Energy".to_string(),
        format!("{:.2}", unsigned32(0x4A) as f64 / 100.0),
    );
    vals.insert(
        "EPS Voltage".to_string(),
        format!("{:.1}", unsigned16(0x4C) as f64 / 10.0),
    );
    vals.insert(
        "EPS Current".to_string(),
        format!("{:.1}", unsigned16(0x4D) as f64 / 10.0),
    );
    vals.insert("EPS VA".to_string(), unsigned16(0x4E).to_string());
    vals.insert(
        "EPS Frequency".to_string(),
        format!("{:.2}", unsigned16(0x4F) as f64 / 100.0),
    );
    vals.insert(
        "Energy Today".to_string(),
        format!("{:.1}", unsigned16(0x50) as f64 / 10.0),
    );
    vals.insert(
        "Energy Total".to_string(),
        format!("{:.3}", unsigned32(0x52) as f64 / 1000.0),
    );
    vals.insert(
        "Battery Temperature".to_string(),
        format!("{:.1}", unsigned16(0x55) as f64 / 10.0),
    );
    vals.insert(
        "Solar Energy Total".to_string(),
        format!("{:.1}", unsigned32(0x70) as f64 / 10.0),
    );

    let battery_power = signed16(0x16);
    let power_budget = battery_power + measured_power;
    vals.insert("Power Budget".to_string(), power_budget.to_string());

    let usage = signed16(0x02) - measured_power;
    vals.insert("Usage".to_string(), usage.to_string());

    vals
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_solax_g4_registers() {
        let mut regs = vec![0u16; 114];
        regs[0x00] = 2300; // Grid Voltage = 230.0V
        regs[0x01] = 105; // Grid Current = 10.5A
        regs[0x02] = 2000; // Inverter Power = 2000W
        regs[0x1C] = 15; // Battery Capacity = 15%
        regs[0x46] = 1000; // Measured Power = 1000W

        let parsed = parse_solax_registers(&regs, 500);
        assert_eq!(parsed.get("Grid Voltage").unwrap(), "230.0");
        assert_eq!(parsed.get("Grid Current").unwrap(), "10.5");
        assert_eq!(parsed.get("Inverter Power").unwrap(), "2000");
        assert_eq!(parsed.get("Battery Capacity").unwrap(), "15");
        assert_eq!(parsed.get("Measured Power").unwrap(), "1000");
        assert_eq!(parsed.get("Requested Battery Power").unwrap(), "500");
    }
}
