use crate::config::{MqttBrokerConfig, SolaxG3ModbusConfig};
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

pub async fn run_solax_g3_driver(
    inverter_name: String,
    hostname: String,
    config: SolaxG3ModbusConfig,
    mqtt_config: MqttBrokerConfig,
    tx_telemetry: tokio::sync::mpsc::Sender<crate::dispatch_manager::TelemetryBatch>,
    cancel_token: CancellationToken,
) {
    let ctx_opt: Arc<Mutex<Option<Context>>> = Arc::new(Mutex::new(None));
    let requested_battery_power = Arc::new(Mutex::new(0i32));

    crate::drivers::modbus_common::spawn_inverter_command_listener(
        "SolaxG3 Log",
        "powerscraper-g3",
        inverter_name.clone(),
        mqtt_config,
        requested_battery_power.clone(),
        cancel_token.clone(),
    )
    .await;

    // Seed status.inverters so the inverter appears in web UI immediately
    if let Ok(mut status) = crate::web_server::get_system_status().lock() {
        let inv = status.inverters.entry(inverter_name.clone()).or_default();
        inv.run_mode = 0;
    }

    let io_timeout = if config.timeout.is_finite() && config.timeout > 0.0 {
        Duration::from_secs_f64(config.timeout)
    } else {
        eprintln!(
            "[SolaxG3 Log] Driver [{}] invalid timeout {}, falling back to 5.0s",
            inverter_name, config.timeout
        );
        Duration::from_secs_f64(5.0)
    };

    // Handle handshake sequence for Hybrid
    let ctx_clone = ctx_opt.clone();
    let hostname_clone = hostname.clone();
    let cancel_token_handshake = cancel_token.clone();
    let inverter_name_handshake = inverter_name.clone();
    tokio::spawn(async move {
        tokio::select! {
            _ = cancel_token_handshake.cancelled() => return,
            _ = sleep(Duration::from_secs(2)) => {}
        }
        let mut lock = ctx_clone.lock().await;
        if lock.is_none() {
            match io_with_timeout(
                io_timeout,
                &cancel_token_handshake,
                resolve_address(&hostname_clone),
            )
            .await
            {
                Ok(addr) => {
                    match io_with_timeout(io_timeout, &cancel_token_handshake, tcp::connect(addr))
                        .await
                    {
                        Ok(ctx) => {
                            *lock = Some(ctx);
                        }
                        Err(e) => {
                            eprintln!(
                                "[SolaxG3 Log] Driver [{}] handshake connect failed: {}",
                                inverter_name_handshake, e
                            );
                        }
                    }
                }
                Err(e) => {
                    eprintln!(
                        "[SolaxG3 Log] Driver [{}] handshake resolve failed: {}",
                        inverter_name_handshake, e
                    );
                }
            }
        }
        if let Some(ref mut ctx) = *lock {
            for (reg, val) in [(0x9F, 30), (0x53, 0), (0x40, 3)] {
                if let Err(e) = io_with_timeout(
                    io_timeout,
                    &cancel_token_handshake,
                    ctx.write_single_register(reg, val),
                )
                .await
                {
                    eprintln!(
                        "[SolaxG3 Log] Driver [{}] handshake write ({:#06x}, {}) failed: {}",
                        inverter_name_handshake, reg, val, e
                    );
                }
            }
        }
    });

    // Main poll loop for G3
    let mut power_budgets = VecDeque::new();
    let avg_samples = config.power_budget_avg_samples.unwrap_or(30);
    let poll_interval = if config.poll_period.is_finite() && config.poll_period > 0.0 {
        Duration::from_secs_f64(config.poll_period)
    } else {
        eprintln!(
            "[SolaxG3 Log] Driver [{}] invalid poll_period {}, falling back to 1.0s",
            inverter_name, config.poll_period
        );
        Duration::from_secs_f64(1.0)
    };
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
                            Ok(mut ctx) => {
                                let pwd = config.installer_password.unwrap_or(2014);
                                if let Err(e) = io_with_timeout(
                                    io_timeout,
                                    &cancel_token,
                                    ctx.write_single_register(0x00, pwd),
                                )
                                .await
                                {
                                    eprintln!(
                                        "[SolaxG3 Log] Driver [{}] unlock write (0x00) failed: {}",
                                        inverter_name, e
                                    );
                                }
                                tokio::select! {
                                    _ = cancel_token.cancelled() => {}
                                    _ = sleep(Duration::from_millis(100)) => {}
                                }

                                if let Err(e) = io_with_timeout(
                                    io_timeout,
                                    &cancel_token,
                                    ctx.write_single_register(0x9F, 30),
                                )
                                .await
                                {
                                    eprintln!(
                                        "[SolaxG3 Log] Driver [{}] remote timeout write (0x9F) failed: {}",
                                        inverter_name, e
                                    );
                                }
                                tokio::select! {
                                    _ = cancel_token.cancelled() => {}
                                    _ = sleep(Duration::from_millis(100)) => {}
                                }

                                *lock = Some(ctx);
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
            let mut reset_connection = false;
            let mut read_data = None;

            if let Some(ref mut ctx) = *lock {
                while let Some((reg, val)) =
                    crate::web_server::pop_pending_modbus_write(&inverter_name)
                {
                    let pwd = config.installer_password.unwrap_or(2014);
                    if let Err(e) = io_with_timeout(
                        io_timeout,
                        &cancel_token,
                        ctx.write_single_register(0x00, pwd),
                    )
                    .await
                    {
                        eprintln!(
                            "[SolaxG3 Log] Driver [{}] manual write unlock (0x00) failed: {}",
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
                            "[SolaxG3 Log] Driver [{}] manual write ({:#06x}, {}) failed: {}",
                            inverter_name, reg, val, e
                        );
                    } else {
                        println!(
                            "[SolaxG3 Log] Driver [{}] manual write ({:#06x}, {}) succeeded",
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

                if needs_update && !cancel_token.is_cancelled() {
                    let clamped_power =
                        (req_power.clamp(i16::MIN as i32, i16::MAX as i32) as i16) as u16;
                    let writes: &[(u16, u16)] = if req_power != 0 {
                        &[(0x51, 1), (0x9F, 30), (0x52, clamped_power)]
                    } else {
                        // Disable remote control mode (0x51 = 0) first so SolaX G3 drops back into
                        // native Self-Use mode; some firmware rejects writing 0x52=0 with
                        // ServerDeviceFailure when remote control is already disabled.
                        &[(0x51, 0), (0x52, 0)]
                    };

                    let mut write_ok = true;
                    for &(reg, val) in writes {
                        if let Err(e) = io_with_timeout(
                            io_timeout,
                            &cancel_token,
                            ctx.write_single_register(reg, val),
                        )
                        .await
                        {
                            let is_modbus_exception = e.kind() == std::io::ErrorKind::Other
                                && e.to_string().contains("Modbus function");
                            if is_modbus_exception && req_power == 0 && reg == 0x52 {
                                // Non-fatal: inverter may reject 0x52=0 when already in Self-Use.
                                continue;
                            }
                            eprintln!(
                                "[SolaxG3 Log] Driver [{}] write_single_register(0x{:02X}, {}) failed: {}",
                                inverter_name, reg, val, e
                            );
                            write_ok = false;
                            if !is_modbus_exception {
                                reset_connection = true;
                                break;
                            }
                        }
                    }

                    if !reset_connection && write_ok {
                        last_written_power = Some(req_power);
                        last_write_time = Some(std::time::Instant::now());
                    }
                }

                if !reset_connection && !cancel_token.is_cancelled() {
                    // Split queries into smaller non-contiguous blocks to avoid Modbus address exceptions
                    let r_a = io_with_timeout(
                        io_timeout,
                        &cancel_token,
                        ctx.read_input_registers(0, 0x29),
                    )
                    .await;
                    if let Ok(a) = r_a {
                        let r_b1 = io_with_timeout(
                            io_timeout,
                            &cancel_token,
                            ctx.read_input_registers(0x40, 20),
                        )
                        .await;
                        let r_b2 = io_with_timeout(
                            io_timeout,
                            &cancel_token,
                            ctx.read_input_registers(0x66, 4),
                        )
                        .await;
                        let r_c1 = io_with_timeout(
                            io_timeout,
                            &cancel_token,
                            ctx.read_input_registers(0x6A, 0x0C),
                        )
                        .await;
                        let r_c2 = io_with_timeout(
                            io_timeout,
                            &cancel_token,
                            ctx.read_input_registers(0xBC, 18),
                        )
                        .await;

                        // Query additional VPP / Throttling registers
                        let r_wactive = io_with_timeout(
                            io_timeout,
                            &cancel_token,
                            ctx.read_input_registers(0x9C, 2),
                        )
                        .await;
                        let r_h_pwrctrl = io_with_timeout(
                            io_timeout,
                            &cancel_token,
                            ctx.read_holding_registers(0x00A6, 1),
                        )
                        .await;
                        let r_h_pwrlim = io_with_timeout(
                            io_timeout,
                            &cancel_token,
                            ctx.read_holding_registers(0x0025, 1),
                        )
                        .await;

                        let mut b = vec![0u16; 42];
                        if let Ok(ref b1) = r_b1 {
                            let len = b1.len().min(30);
                            b[0..len].copy_from_slice(&b1[0..len]);
                        }
                        if let Ok(ref b2) = r_b2 {
                            let len = b2.len().min(4);
                            b[38..38 + len].copy_from_slice(&b2[0..len]);
                        }
                        let mut c = vec![0u16; 100];
                        if let Ok(ref c1) = r_c1 {
                            let len = c1.len().min(12);
                            c[0..len].copy_from_slice(&c1[0..len]);
                        }
                        if let Ok(ref c2) = r_c2 {
                            let len = c2.len().min(18);
                            let start = 0xBC - 0x6A; // 82
                            c[start..start + len].copy_from_slice(&c2[0..len]);
                        }

                        let w_active_power = r_wactive.ok().and_then(|regs| {
                            if regs.len() >= 2 {
                                let low = regs[0] as u32;
                                let high = regs[1] as u32;
                                Some((low | (high << 16)) as i32)
                            } else {
                                None
                            }
                        });
                        let modbus_power_control =
                            r_h_pwrctrl.ok().and_then(|regs| regs.first().copied());
                        let power_limits_percent =
                            r_h_pwrlim.ok().and_then(|regs| regs.first().copied());

                        read_data = Some((
                            a,
                            b,
                            c,
                            w_active_power,
                            modbus_power_control,
                            power_limits_percent,
                        ));
                    } else {
                        println!(
                            "Driver [{}] Modbus read fail: r_a={:?}",
                            inverter_name,
                            r_a.as_ref().err()
                        );
                        reset_connection = true;
                    }
                }
            }

            if reset_connection {
                *lock = None;
            }

            if let Some((a, b, c, wap, mpc, plp)) = read_data {
                Ok((a, b, c, wap, mpc, plp))
            } else {
                Err(std::io::Error::new(
                    std::io::ErrorKind::ConnectionReset,
                    "Failed to read core Modbus blocks",
                ))
            }
        };

        match read_res {
            Ok((reg_a, reg_b, reg_c, wap, mpc, plp)) => {
                if reg_a.len() >= 0x27 && reg_b.len() >= 0x14 {
                    let mut vals =
                        parse_hybrid_registers(&reg_a, &reg_b, &reg_c, req_power, wap, mpc, plp);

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

                    let inv_fault = vals
                        .get("Inverter Fault")
                        .and_then(|v| v.parse::<u32>().ok());
                    let chg_fault = vals
                        .get("Charger Fault")
                        .and_then(|v| v.parse::<u32>().ok());
                    let mgr_fault = vals
                        .get("Manager Fault")
                        .and_then(|v| v.parse::<u32>().ok());
                    let bms_warn = vals.get("BMS Warning").and_then(|v| v.parse::<u32>().ok());

                    let (is_err, err_text) = decipher_solax_v321_faults(
                        run_mode, inv_fault, chg_fault, mgr_fault, bms_warn,
                    );

                    if let Ok(mut status) = crate::web_server::get_system_status().lock() {
                        let inv = status.inverters.entry(inverter_name.clone()).or_default();
                        inv.battery_capacity = bat_cap;
                        inv.battery_power = bat_pow;
                        inv.pv_power = pv1 + pv2;
                        inv.run_mode = run_mode;
                        inv.inverter_fault = inv_fault;
                        inv.charger_fault = chg_fault;
                        inv.manager_fault = mgr_fault;
                        inv.bms_warning = bms_warn;
                        inv.is_error = is_err;
                        inv.error_text = err_text;
                        inv.raw_metrics = vals.clone();
                        inv.driver_type = Some("Solax-G3-Modbus".to_string());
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
                                "[SolaxG3 Log] Driver [{}] failed to send telemetry batch: {}",
                                inverter_name, e
                            );
                        }
                    }
                }
            }
            Err(e) => {
                println!("Driver [{}] failed to poll: {}", inverter_name, e);
                tokio::select! {
                    _ = cancel_token.cancelled() => break,
                    _ = sleep(Duration::from_secs(2)) => {}
                }
            }
        }

        tokio::select! {
            _ = cancel_token.cancelled() => break,
            _ = sleep(poll_interval) => {}
        }
    }
}

fn parse_hybrid_registers(
    reg_a: &[u16],
    reg_b: &[u16],
    reg_c: &[u16],
    requested_battery_power: i32,
    w_active_power: Option<i32>,
    modbus_power_control: Option<u16>,
    power_limits_percent: Option<u16>,
) -> HashMap<String, String> {
    let mut vals = HashMap::new();

    if let Some(wap) = w_active_power {
        vals.insert("Active Remote Power Target".to_string(), wap.to_string());
    }
    if let Some(mpc) = modbus_power_control {
        vals.insert("Modbus Power Control State".to_string(), mpc.to_string());
    }
    if let Some(plp) = power_limits_percent {
        vals.insert("Power Limits Percent".to_string(), plp.to_string());
    }

    let u16_a = |addr: usize| -> u32 { reg_a.get(addr).copied().unwrap_or(0) as u32 };
    let i16_a = |addr: usize| -> i32 { reg_a.get(addr).copied().unwrap_or(0) as i16 as i32 };
    let u32_a_split = |addr_l: usize, addr_h: usize| -> u32 {
        let low = reg_a.get(addr_l).copied().unwrap_or(0) as u32;
        let high = reg_a.get(addr_h).copied().unwrap_or(0) as u32;
        low | (high << 16)
    };
    let u32_a = |addr: usize| -> u32 { u32_a_split(addr, addr + 1) };

    let u16_b = |addr: usize| -> u32 {
        addr.checked_sub(0x40)
            .and_then(|i| reg_b.get(i).copied())
            .unwrap_or(0) as u32
    };
    let u32_b = |addr: usize| -> u32 {
        let low = u16_b(addr);
        let high = u16_b(addr + 1);
        low | (high << 16)
    };
    let i32_b = |addr: usize| -> i32 { u32_b(addr) as i32 };

    let u16_c = |addr: usize| -> u32 {
        addr.checked_sub(0x6A)
            .and_then(|i| reg_c.get(i).copied())
            .unwrap_or(0) as u32
    };
    let i16_c = |addr: usize| -> i32 { u16_c(addr) as u16 as i32 };
    let u32_c = |addr: usize| -> u32 {
        let low = u16_c(addr);
        let high = u16_c(addr + 1);
        low | (high << 16)
    };

    vals.insert(
        "Requested Battery Power".to_string(),
        requested_battery_power.to_string(),
    );
    let grid_v = format!("{:.1}", u16_a(0x00) as f64 / 10.0);
    vals.insert("Grid Voltage".to_string(), grid_v.clone());
    vals.insert("Grid Voltage X1".to_string(), grid_v);

    let grid_c = format!("{:.1}", i16_a(0x01) as f64 / 10.0);
    vals.insert("Grid Current".to_string(), grid_c.clone());
    vals.insert("Grid Current X1".to_string(), grid_c);

    let inv_p = i16_a(0x02).to_string();
    vals.insert("Inverter Power".to_string(), inv_p.clone());
    vals.insert("Inverter Power X1".to_string(), inv_p);

    let pv1_v = format!("{:.1}", u16_a(0x03) as f64 / 10.0);
    vals.insert("PV1 Voltage".to_string(), pv1_v.clone());
    vals.insert("PV1 Voltage Hybrid".to_string(), pv1_v);

    let pv2_v = format!("{:.1}", u16_a(0x04) as f64 / 10.0);
    vals.insert("PV2 Voltage".to_string(), pv2_v.clone());
    vals.insert("PV2 Voltage Hybrid".to_string(), pv2_v);

    let pv1_c = format!("{:.1}", u16_a(0x05) as f64 / 10.0);
    vals.insert("PV1 Current".to_string(), pv1_c.clone());
    vals.insert("PV1 Current Hybrid".to_string(), pv1_c);

    let pv2_c = format!("{:.1}", u16_a(0x06) as f64 / 10.0);
    vals.insert("PV2 Current".to_string(), pv2_c.clone());
    vals.insert("PV2 Current Hybrid".to_string(), pv2_c);

    let grid_f = format!("{:.2}", u16_a(0x07) as f64 / 100.0);
    vals.insert("Grid Frequency".to_string(), grid_f.clone());
    vals.insert("Grid Frequency X1".to_string(), grid_f);
    vals.insert("Inner Temp".to_string(), i16_a(0x08).to_string());
    vals.insert("Run Mode".to_string(), u16_a(0x09).to_string());
    vals.insert("PV1 Power".to_string(), u16_a(0x0a).to_string());
    vals.insert("PV2 Power".to_string(), u16_a(0x0b).to_string());
    vals.insert(
        "Battery Voltage".to_string(),
        format!("{:.1}", i16_a(0x14) as f64 / 10.0),
    );
    vals.insert(
        "Battery Current".to_string(),
        format!("{:.1}", i16_a(0x15) as f64 / 10.0),
    );
    vals.insert("Battery Power".to_string(), (-i16_a(0x16)).to_string());
    vals.insert("BMS Connect State".to_string(), u16_a(0x17).to_string());
    vals.insert("Battery Temperature".to_string(), i16_a(0x18).to_string());
    vals.insert(
        "Charger Boost Temperature".to_string(),
        i16_a(0x19).to_string(),
    );
    vals.insert("Battery Capacity".to_string(), u16_a(0x1C).to_string());
    vals.insert(
        "Battery Energy Discharged".to_string(),
        format!("{:.1}", u32_a(0x1D) as f64 / 10.0),
    );
    vals.insert(
        "BMS Warning".to_string(),
        u32_a_split(0x1F, 0x26).to_string(),
    );
    vals.insert(
        "Battery Energy Discharged Today".to_string(),
        u16_a(0x20).to_string(),
    );
    vals.insert(
        "Battery Energy Charged".to_string(),
        format!("{:.1}", u32_a(0x21) as f64 / 10.0),
    );
    vals.insert(
        "Battery Energy Charged Today".to_string(),
        u16_a(0x23).to_string(),
    );
    vals.insert(
        "BMS Max Charge Current".to_string(),
        format!("{:.1}", u16_a(0x24) as f64 / 10.0),
    );
    vals.insert(
        "BMS Max Discharge Current".to_string(),
        format!("{:.1}", u16_a(0x25) as f64 / 10.0),
    );
    if reg_a.len() >= 0x29 {
        vals.insert(
            "Battery State of Health".to_string(),
            u16_a(0x28).to_string(),
        );
    }

    // Block B
    vals.insert("Inverter Fault".to_string(), u32_b(0x40).to_string());
    vals.insert("Charger Fault".to_string(), u16_b(0x42).to_string());
    vals.insert("Manager Fault".to_string(), u16_b(0x43).to_string());
    let measured_power = i32_b(0x46);
    vals.insert("Measured Power".to_string(), measured_power.to_string());
    vals.insert(
        "Feed In Energy".to_string(),
        format!("{:.2}", u32_b(0x48) as f64 / 100.0),
    );
    vals.insert(
        "Consumed Energy".to_string(),
        format!("{:.2}", u32_b(0x4A) as f64 / 100.0),
    );
    vals.insert(
        "EPS Voltage".to_string(),
        format!("{:.1}", u16_b(0x4C) as f64 / 10.0),
    );
    vals.insert(
        "EPS Current".to_string(),
        format!("{:.1}", u16_b(0x4D) as f64 / 10.0),
    );
    vals.insert("EPS VA".to_string(), u16_b(0x4E).to_string());
    vals.insert(
        "EPS Frequency".to_string(),
        format!("{:.2}", u16_b(0x4F) as f64 / 100.0),
    );
    vals.insert(
        "Energy Today".to_string(),
        format!("{:.1}", u16_b(0x50) as f64 / 10.0),
    );
    vals.insert(
        "Energy Total".to_string(),
        format!("{:.3}", u32_b(0x52) as f64 / 1000.0),
    );
    if reg_b.len() >= (0x69 - 0x40 + 1) {
        vals.insert(
            "Bus Voltage".to_string(),
            format!("{:.1}", u16_b(0x66) as f64 / 10.0),
        );
        vals.insert(
            "DC Voltage Fault".to_string(),
            format!("{:.1}", u16_b(0x67) as f64 / 10.0),
        );
        vals.insert("Overload Fault".to_string(), u16_b(0x68).to_string());
        vals.insert("Battery Voltage Fault".to_string(), u16_b(0x69).to_string());
    } else if reg_b.len() >= 39 {
        vals.insert(
            "Bus Voltage".to_string(),
            format!("{:.1}", u16_b(0x66) as f64 / 10.0),
        );
    }

    // Block C: Three Phase Grid Telemetry & BMS (0x6A..0xCD)
    if reg_c.len() >= 0x0C {
        vals.insert(
            "Phase 1 Grid Voltage".to_string(),
            format!("{:.1}", u16_c(0x6A) as f64 / 10.0),
        );
        vals.insert(
            "Phase 1 Grid Current".to_string(),
            format!("{:.1}", i16_c(0x6B) as f64 / 10.0),
        );
        vals.insert("Phase 1 Grid Power".to_string(), i16_c(0x6C).to_string());
        vals.insert(
            "Phase 2 Grid Voltage".to_string(),
            format!("{:.1}", u16_c(0x6E) as f64 / 10.0),
        );
        vals.insert(
            "Phase 2 Grid Current".to_string(),
            format!("{:.1}", i16_c(0x6F) as f64 / 10.0),
        );
        vals.insert("Phase 2 Grid Power".to_string(), i16_c(0x70).to_string());
        vals.insert(
            "Phase 3 Grid Voltage".to_string(),
            format!("{:.1}", u16_c(0x72) as f64 / 10.0),
        );
        vals.insert(
            "Phase 3 Grid Current".to_string(),
            format!("{:.1}", i16_c(0x73) as f64 / 10.0),
        );
        vals.insert("Phase 3 Grid Power".to_string(), i16_c(0x74).to_string());
    }

    if reg_c.len() >= 96 {
        let battery_power_c = i16_c(0xC4);
        let measured_power_x3_p1 = i16_c(0xBE);
        let measured_power_x3_p2 = i16_c(0xBF);
        let measured_power_x3_p3 = i16_c(0xC0);
        vals.insert(
            "Grid Power (P1)".to_string(),
            measured_power_x3_p1.to_string(),
        );
        vals.insert(
            "Grid Power (P2)".to_string(),
            measured_power_x3_p2.to_string(),
        );
        vals.insert(
            "Grid Power (P3)".to_string(),
            measured_power_x3_p3.to_string(),
        );
        vals.insert(
            "Battery Temperature (Hybrid)".to_string(),
            i16_c(0xC6).to_string(),
        );
        vals.insert("Inner Temp (Hybrid)".to_string(), i16_c(0xC8).to_string());
        vals.insert("Inverter Power (X3)".to_string(), i16_c(0xC5).to_string());
        vals.insert("Run Mode 2".to_string(), u16_c(0xBF).to_string());
        vals.insert("BMS Connected".to_string(), u16_c(0xC5).to_string());

        if reg_c.len() >= (0xCD - 0x6A + 1) {
            vals.insert("BMS Error".to_string(), u16_c(0xCA).to_string());
            vals.insert("BMS Warning (Hybrid)".to_string(), u16_c(0xCB).to_string());
            vals.insert("BMS Energy Throughput".to_string(), u32_c(0xCC).to_string());
        }

        let power_budget = battery_power_c
            + measured_power
            + measured_power_x3_p1
            + measured_power_x3_p2
            + measured_power_x3_p3;
        vals.insert("Power Budget".to_string(), power_budget.to_string());

        let grid_power = i16_c(0xBC);
        let usage = grid_power - measured_power;
        vals.insert("Usage".to_string(), usage.to_string());
    } else {
        let battery_power = i16_a(0x16);
        let power_budget = battery_power + measured_power;
        vals.insert("Power Budget".to_string(), power_budget.to_string());

        let usage = i16_a(0x02) - measured_power;
        vals.insert("Usage".to_string(), usage.to_string());
    }

    vals
}

pub fn decipher_solax_v321_faults(
    run_mode: u32,
    inv_fault: Option<u32>,
    chg_fault: Option<u32>,
    mgr_fault: Option<u32>,
    bms_warning: Option<u32>,
) -> (bool, Option<String>) {
    let mut errors = Vec::new();

    match run_mode {
        3 => errors.push("Run Mode: Fault Mode".to_string()),
        4 => errors.push("Run Mode: Permanent Fault Mode".to_string()),
        _ => {}
    }

    if let Some(f) = inv_fault {
        if f > 0 {
            let labels = [
                "HardwareTrip",
                "MainsLostFault",
                "GridVoltFault",
                "GridFreqFault",
                "PvVoltFault",
                "BusVoltFault",
                "Bat Volt Fault",
                "Ac10Mins_Voltage_Fault",
                "Dci_OCP_Fault",
                "Dcv_OCP_Fault",
                "SW_OCP_Fault",
                "RC_OCP_Fault",
                "IsolationFault",
                "TemperatureOverFault",
                "BatConDir_Fault",
                "SampleConsistenceFault",
                "EpsOverLoad",
                "EPS_OCP_Fault / OverLoad",
                "InputConfigFault",
                "FirmwareVerFault / EPSBatPowerLow",
                "EPSBatPowerLow / Hybrid_IRelayFault",
                "PhaseAngleFault",
                "PLL_OverTime",
                "ParallelFault / BMS_Lost",
                "Inter_Com_Fault",
                "Fan Fault",
                "HCT_AC_DeviceFault",
                "EepromFault",
                "ResidualCurrent_DeviceFault",
                "EpsRelayFault",
                "GridRelayFault",
                "BatRelayFault / Other_DeviceFault",
            ];
            for i in 0..32 {
                if (f & (1u32 << i)) != 0 {
                    if i < labels.len() {
                        errors.push(format!("Inverter Fault: {}", labels[i]));
                    } else {
                        errors.push(format!("Inverter Fault: Bit {}", i));
                    }
                }
            }
        }
    }

    if let Some(f) = chg_fault {
        if f > 0 {
            let labels = [
                "Boost over current",
                "Battery over current",
                "Battery over volt",
                "Boost over volt",
                "Charger BUS over volt",
                "Charger FAN Fault",
                "Charger EPS OverLoad",
                "Charger Temp High ERR",
                "Charger Temp Lower ERR",
                "Battery awaken Failed",
                "Charger Current Sensor Boost Fault",
                "Charger Current Sensor Bat Fault",
                "Charger EEPROM WR Fault",
                "Charger UnRecover FAN Fault",
                "Spi ERR",
                "Charger CanERR",
            ];
            for i in 0..16 {
                if (f & (1u32 << i)) != 0 {
                    if i < labels.len() {
                        errors.push(format!("Charger Fault: {}", labels[i]));
                    } else {
                        errors.push(format!("Charger Fault: Bit {}", i));
                    }
                }
            }
        }
    }

    if let Some(f) = mgr_fault {
        if f > 0 {
            let labels = [
                "Internet IC (DM9000) Error",       // Bit 0
                "Real_Time IC (RTC) Error",         // Bit 1
                "EEPROM Error",                     // Bit 2
                "Inter communication (CAN) Error",  // Bit 3
                "CT or meter connection missing",   // Bit 4
                "Battery Temp Low",                 // Bit 5
                "Battery Temp High",                // Bit 6
                "DSP Run Boot Fault",               // Bit 7
                "Arc Self-Test Fault",              // Bit 8
                "Meter Fault (CT/Meter Comm Loss)", // Bit 9
                "Bypass Relay Fault",               // Bit 10
                "Arc Hardware Fault",               // Bit 11
                "Parallel Comm Fault",              // Bit 12
                "Fan 1 Fault",                      // Bit 13
                "Fan 2 Fault",                      // Bit 14
                "Australian 2030.5 Com Timeout",    // Bit 15
            ];
            for i in 0..16 {
                if (f & (1u32 << i)) != 0 {
                    if i < labels.len() {
                        errors.push(format!("Manager Fault: {}", labels[i]));
                    } else {
                        errors.push(format!("Manager Fault: Bit {}", i));
                    }
                }
            }
        }
    }

    if let Some(f) = bms_warning {
        if f > 0 {
            let labels = [
                "BMS_Disconnected",
                "BMS_Alarm",
                "BMS_OverVoltage",
                "BMS_LowerVoltage",
                "BMS_ChargeOverCurrent",
                "BMS_DishargeOverCurrent",
                "BMS_TemHighWarning",
                "BMS_TemLowWarning",
                "BMS_CellImblance",
            ];
            for i in 0..9 {
                if (f & (1u32 << i)) != 0 {
                    if i < labels.len() {
                        errors.push(format!("BMS Warning: {}", labels[i]));
                    } else {
                        errors.push(format!("BMS Warning: Bit {}", i));
                    }
                }
            }
        }
    }

    if !errors.is_empty() {
        (true, Some(errors.join(" | ")))
    } else {
        (false, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_solax_g3_registers() {
        let mut reg_a = vec![0u16; 41];
        let mut reg_b = vec![0u16; 30];
        let mut reg_c = vec![0u16; 14];

        reg_a[0x00] = 2300; // Grid Voltage = 230.0V
        reg_a[0x01] = 105; // Grid Current = 10.5A
        reg_a[0x02] = 2000; // Inverter Power = 2000W
        reg_a[0x1C] = 15; // Battery Capacity = 15%
        reg_a[0x28] = 99; // Battery State of Health = 99%
        reg_b[0x46 - 0x40] = 1000; // Measured Power = 1000W

        // 3-Phase Grid Telemetry (R=0x6A..0x6D, S=0x6E..0x71, T=0x72..0x75)
        reg_c[0x6A - 0x6A] = 2310; // Phase 1 Voltage = 231.0V
        reg_c[0x6B - 0x6A] = 50; // Phase 1 Current = 5.0A
        reg_c[0x6C - 0x6A] = 1155; // Phase 1 Power = 1155W
        reg_c[0x6E - 0x6A] = 2295; // Phase 2 Voltage = 229.5V
        reg_c[0x6F - 0x6A] = 48; // Phase 2 Current = 4.8A
        reg_c[0x70 - 0x6A] = 1100; // Phase 2 Power = 1100W
        reg_c[0x72 - 0x6A] = 2305; // Phase 3 Voltage = 230.5V
        reg_c[0x73 - 0x6A] = 52; // Phase 3 Current = 5.2A
        reg_c[0x74 - 0x6A] = 1198; // Phase 3 Power = 1198W

        let parsed = parse_hybrid_registers(&reg_a, &reg_b, &reg_c, 500, None, None, None);
        assert_eq!(parsed.get("Grid Voltage").unwrap(), "230.0");
        assert_eq!(parsed.get("Grid Current").unwrap(), "10.5");
        assert_eq!(parsed.get("Inverter Power").unwrap(), "2000");
        assert_eq!(parsed.get("Battery Capacity").unwrap(), "15");
        assert_eq!(parsed.get("Battery State of Health").unwrap(), "99");
        assert_eq!(parsed.get("Measured Power").unwrap(), "1000");
        assert_eq!(parsed.get("Requested Battery Power").unwrap(), "500");
        assert_eq!(parsed.get("Phase 1 Grid Voltage").unwrap(), "231.0");
        assert_eq!(parsed.get("Phase 1 Grid Current").unwrap(), "5.0");
        assert_eq!(parsed.get("Phase 1 Grid Power").unwrap(), "1155");
        assert_eq!(parsed.get("Phase 2 Grid Voltage").unwrap(), "229.5");
        assert_eq!(parsed.get("Phase 2 Grid Current").unwrap(), "4.8");
        assert_eq!(parsed.get("Phase 2 Grid Power").unwrap(), "1100");
        assert_eq!(parsed.get("Phase 3 Grid Voltage").unwrap(), "230.5");
        assert_eq!(parsed.get("Phase 3 Grid Current").unwrap(), "5.2");
        assert_eq!(parsed.get("Phase 3 Grid Power").unwrap(), "1198");
    }

    #[test]
    fn test_decipher_solax_v321_meter_fault() {
        let (is_err, err_text) =
            decipher_solax_v321_faults(3, Some(0), Some(0), Some(512), Some(0));
        assert!(is_err);
        assert!(err_text.is_some());
        let msg = err_text.unwrap();
        assert!(msg.contains("Run Mode: Fault Mode"));
        assert!(msg.contains("Manager Fault: Meter Fault (CT/Meter Comm Loss)"));
    }
}
