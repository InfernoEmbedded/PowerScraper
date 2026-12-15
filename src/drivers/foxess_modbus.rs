use crate::config::{FoxessModbusConfig, MqttBrokerConfig};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use tokio::sync::Mutex;
use tokio::time::{Duration, sleep};
use tokio_modbus::client::{Context, Reader, Writer};
use tokio_modbus::prelude::{Slave, rtu, tcp};
use tokio_serial::{ClearBuffer, Parity, SerialPort, SerialStream, StopBits};
use tokio_util::sync::CancellationToken;

fn safe_duration(secs: f64, min_secs: f64, default_secs: f64) -> Duration {
    let val = if secs.is_finite() && secs > 0.0 {
        secs.max(min_secs)
    } else {
        default_secs
    };
    Duration::from_secs_f64(val)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoxessArchitecture {
    Auto,
    Modern,         // V1.05 spec / H3-Pro / H3-Smart / KH / H1-G2 (holding registers)
    ClassicInput,   // H1-G1 / AC1 / H3-G1 (input registers 0x04 at 11000)
    ClassicHolding, // H1 LAN / firmware mapping holding registers at 31000
}

async fn resolve_address(host: &str) -> std::io::Result<std::net::SocketAddr> {
    let host_with_port = if host.contains(':') {
        host.to_string()
    } else {
        format!("{}:502", host)
    };
    let mut addrs = tokio::net::lookup_host(&host_with_port).await?;
    if let Some(addr) = addrs.next() {
        Ok(addr)
    } else {
        Err(std::io::Error::new(
            std::io::ErrorKind::AddrNotAvailable,
            format!("Could not resolve address: {}", host),
        ))
    }
}

async fn connect_modbus(
    hostname: &str,
    slave_id: u8,
    timeout_dur: Duration,
) -> Result<Context, std::io::Error> {
    if hostname.starts_with("/dev/") || hostname.starts_with("COM") {
        // Serial RTU connection
        let builder = tokio_serial::new(hostname, 9600)
            .parity(Parity::None)
            .stop_bits(StopBits::One)
            .timeout(timeout_dur);
        let port = SerialStream::open(&builder)?;
        let _ = port.clear(ClearBuffer::All);
        let ctx = rtu::attach_slave(port, Slave(slave_id));
        Ok(ctx)
    } else {
        // Modbus TCP connection
        let addr = resolve_address(hostname).await?;
        let ctx = tcp::connect_slave(addr, Slave(slave_id)).await?;
        Ok(ctx)
    }
}

pub async fn run_foxess_modbus_driver(
    inverter_name: String,
    hostname: String,
    config: FoxessModbusConfig,
    mqtt_config: MqttBrokerConfig,
    tx_telemetry: tokio::sync::mpsc::Sender<crate::dispatch_manager::TelemetryBatch>,
    cancel_token: CancellationToken,
) {
    let slave_id = config.slave_id.unwrap_or(247);
    let configured_model = match config
        .model
        .as_deref()
        .unwrap_or("auto")
        .to_lowercase()
        .as_str()
    {
        "modern" | "h3-pro" | "h3-smart" | "kh" | "h1-g2" => FoxessArchitecture::Modern,
        "classic" | "h1" | "ac1" | "aio" | "h3" => FoxessArchitecture::ClassicInput,
        _ => FoxessArchitecture::Auto,
    };

    let ctx_opt: Arc<Mutex<Option<Context>>> = Arc::new(Mutex::new(None));
    let requested_battery_power = Arc::new(Mutex::new(0i32));

    crate::drivers::modbus_common::spawn_inverter_command_listener(
        "FoxESS Driver",
        "powerscraper-foxess",
        inverter_name.clone(),
        mqtt_config,
        requested_battery_power.clone(),
        cancel_token.clone(),
    )
    .await;

    let mut power_budgets = VecDeque::new();
    let avg_samples = config.power_budget_avg_samples.unwrap_or(30).max(1);
    let poll_interval = safe_duration(config.poll_period, 1.0, 5.0);
    let timeout_dur = safe_duration(config.timeout, 0.5, 5.0);
    let mut consecutive_errors = 0u32;
    let mut last_written_power: Option<i32> = None;
    let mut last_write_time: Option<std::time::Instant> = None;
    let mut current_arch = configured_model;

    loop {
        if cancel_token.is_cancelled() {
            break;
        }
        let req_power = *requested_battery_power.lock().await;

        let read_res = {
            let mut lock = ctx_opt.lock().await;
            if lock.is_none() {
                let conn_res = tokio::select! {
                    _ = cancel_token.cancelled() => break,
                    res = tokio::time::timeout(
                        timeout_dur,
                        connect_modbus(&hostname, slave_id, timeout_dur),
                    ) => res,
                };
                match conn_res {
                    Ok(Ok(ctx)) => {
                        *lock = Some(ctx);
                        consecutive_errors = 0;
                        println!(
                            "FoxESS Driver [{}] connected to {} (Slave ID: {})",
                            inverter_name, hostname, slave_id
                        );
                    }
                    Ok(Err(e)) => {
                        println!(
                            "FoxESS Driver [{}] failed to connect to {}: {}",
                            inverter_name, hostname, e
                        );
                    }
                    Err(_) => {
                        println!(
                            "FoxESS Driver [{}] connection to {} timed out after {:.1}s",
                            inverter_name,
                            hostname,
                            timeout_dur.as_secs_f64()
                        );
                    }
                }
            }

            if let Some(ref mut ctx) = *lock {
                // If architecture is Auto, detect it on first successful poll
                if current_arch == FoxessArchitecture::Auto {
                    let arch_res = tokio::select! {
                        _ = cancel_token.cancelled() => break,
                        res = tokio::time::timeout(timeout_dur, detect_architecture(ctx)) => res,
                    };
                    match arch_res {
                        Ok(arch) => {
                            current_arch = arch;
                            println!(
                                "FoxESS Driver [{}] detected architecture: {:?}",
                                inverter_name, current_arch
                            );
                        }
                        Err(_) => {
                            eprintln!(
                                "FoxESS Driver [{}] architecture detection timed out after {:.1}s",
                                inverter_name,
                                timeout_dur.as_secs_f64()
                            );
                        }
                    }
                }

                // Dynamic Active Power Control (Heartbeat / Watchdog Control)
                let needs_update = match (last_written_power, last_write_time) {
                    (Some(lp), Some(lt)) => {
                        lp != req_power || lt.elapsed() >= Duration::from_secs(10)
                    }
                    _ => true,
                };

                if needs_update {
                    let write_res = tokio::select! {
                        _ = cancel_token.cancelled() => break,
                        res = tokio::time::timeout(
                            timeout_dur,
                            dispatch_remote_control(ctx, current_arch, req_power),
                        ) => res,
                    };
                    match write_res {
                        Ok(Ok(())) => {
                            last_written_power = Some(req_power);
                            last_write_time = Some(std::time::Instant::now());
                        }
                        Ok(Err(ref e)) => {
                            eprintln!(
                                "FoxESS Driver [{}] remote control command failed: {}",
                                inverter_name, e
                            );
                        }
                        Err(_) => {
                            eprintln!(
                                "FoxESS Driver [{}] remote control command timed out after {:.1}s",
                                inverter_name,
                                timeout_dur.as_secs_f64()
                            );
                        }
                    }
                }

                // Poll telemetry according to the active architecture in small safe chunks (<= 8 regs)
                let poll_res = tokio::select! {
                    _ = cancel_token.cancelled() => break,
                    res = tokio::time::timeout(
                        timeout_dur,
                        poll_foxess_telemetry(ctx, current_arch, req_power),
                    ) => res,
                };
                match poll_res {
                    Ok(Ok(vals)) => {
                        consecutive_errors = 0;
                        Ok(vals)
                    }
                    Ok(Err(e)) => {
                        consecutive_errors += 1;
                        if consecutive_errors >= 3 {
                            println!(
                                "FoxESS Driver [{}] 3 consecutive poll errors, resetting connection",
                                inverter_name
                            );
                            *lock = None;
                        }
                        Err(e)
                    }
                    Err(_) => {
                        consecutive_errors += 1;
                        let err = std::io::Error::new(
                            std::io::ErrorKind::TimedOut,
                            format!("Poll timed out after {:.1}s", timeout_dur.as_secs_f64()),
                        );
                        if consecutive_errors >= 3 {
                            println!(
                                "FoxESS Driver [{}] 3 consecutive poll errors, resetting connection",
                                inverter_name
                            );
                            *lock = None;
                        }
                        Err(err)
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
            Ok(mut vals) => {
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
                    inv.driver_type = Some("Foxess-Modbus".to_string());
                    inv.last_updated = Some(
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap()
                            .as_secs(),
                    );
                }

                // Add power budget average calculation if present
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

                // Send numeric telemetry batch for database and PowerManager
                let mut numeric_metrics = HashMap::new();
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
                    let _ = tx_telemetry.try_send(batch);
                }
            }
            Err(e) => {
                println!("FoxESS Driver [{}] poll error: {}", inverter_name, e);
            }
        }

        tokio::select! {
            _ = cancel_token.cancelled() => break,
            _ = sleep(poll_interval) => {}
        }
    }
}

/// Auto-detects whether the inverter uses the Modern (V1.05 / 3xxxx), Classic Input (11xxx),
/// or Classic Holding (31xxx) register layout.
async fn detect_architecture(ctx: &mut Context) -> FoxessArchitecture {
    // 1. Try reading Modern BMS SoC at 37612 (1 register)
    if let Ok(regs) = ctx.read_holding_registers(37612, 1).await {
        if !regs.is_empty() && regs[0] <= 100 {
            return FoxessArchitecture::Modern;
        }
    }
    sleep(Duration::from_millis(50)).await;

    // 2. Try reading Classic Input SoC at 11036 (1 register)
    if let Ok(regs) = ctx.read_input_registers(11036, 1).await {
        if !regs.is_empty() && regs[0] <= 100 {
            return FoxessArchitecture::ClassicInput;
        }
    }
    sleep(Duration::from_millis(50)).await;

    // 3. Try reading Classic Holding SoC at 31036 or 31024
    if let Ok(regs) = ctx.read_holding_registers(31036, 1).await {
        if !regs.is_empty() && regs[0] <= 100 {
            return FoxessArchitecture::ClassicHolding;
        }
    }

    // Default to Modern if indeterminate
    FoxessArchitecture::Modern
}

/// Sends active battery remote control commands with watchdog heartbeat
async fn dispatch_remote_control(
    ctx: &mut Context,
    arch: FoxessArchitecture,
    req_power: i32,
) -> Result<(), std::io::Error> {
    match arch {
        FoxessArchitecture::Modern | FoxessArchitecture::Auto => {
            if req_power != 0 {
                // 1. Enable remote control targeting Battery (0x0005: Bit 0 = enable, Bits 3:2 = 01 Battery)
                ctx.write_single_register(46001, 0x0005).await?;
                sleep(Duration::from_millis(40)).await;
                // 2. Set watchdog timeout to 30 seconds
                ctx.write_single_register(46002, 30).await?;
                sleep(Duration::from_millis(40)).await;
                // 3. Write active power command (W, int32 little-endian; negative = charge, positive = discharge)
                let cmd_power = -req_power;
                let low = (cmd_power & 0xFFFF) as u16;
                let high = ((cmd_power >> 16) & 0xFFFF) as u16;
                ctx.write_multiple_registers(46003, &[low, high]).await?;
            } else {
                // Disable remote control
                ctx.write_single_register(46001, 0).await?;
            }
        }
        FoxessArchitecture::ClassicInput | FoxessArchitecture::ClassicHolding => {
            if req_power != 0 {
                // 1. Enable remote control (44000)
                ctx.write_single_register(44000, 1).await?;
                sleep(Duration::from_millis(40)).await;
                // 2. Set watchdog timeout to 30 seconds (44001)
                ctx.write_single_register(44001, 30).await?;
                sleep(Duration::from_millis(40)).await;
                // 3. Write power command (W; negative = charge, positive = discharge)
                let cmd_power = req_power
                    .saturating_neg()
                    .clamp(i16::MIN as i32, i16::MAX as i32);
                ctx.write_single_register(44002, cmd_power as i16 as u16)
                    .await?;
            } else {
                // Disable remote control
                ctx.write_single_register(44000, 0).await?;
            }
        }
    }
    Ok(())
}

async fn read_classic_block(
    ctx: &mut Context,
    is_input: bool,
    addr: u16,
    cnt: u16,
) -> Result<Vec<u16>, std::io::Error> {
    if is_input {
        ctx.read_input_registers(addr, cnt).await
    } else {
        // Holding registers mapped at 31000 + offset
        ctx.read_holding_registers(31000 + (addr - 11000), cnt)
            .await
    }
}

/// Polls telemetry registers in chunks of <= 8 registers with inter-chunk pacing
async fn poll_foxess_telemetry(
    ctx: &mut Context,
    arch: FoxessArchitecture,
    req_power: i32,
) -> Result<HashMap<String, String>, std::io::Error> {
    let mut vals = HashMap::new();
    let mut successful_reads = 0usize;

    match arch {
        FoxessArchitecture::Modern | FoxessArchitecture::Auto => {
            // Block 1: BMS (37609..=37612 - 4 regs)
            if let Ok(bms) = ctx.read_holding_registers(37609, 4).await {
                if bms.len() >= 4 {
                    successful_reads += 1;
                    let v_bat = (bms[0] as f64) / 10.0;
                    let i_bat = (bms[1] as i16 as f64) / 10.0;
                    let t_bat = bms[2] as i16;
                    let soc = bms[3];
                    let p_bat = (v_bat * i_bat).round() as i32; // >0 charging, <0 discharging

                    vals.insert("Battery Voltage".to_string(), format!("{:.1}", v_bat));
                    vals.insert("Battery Current".to_string(), format!("{:.1}", i_bat));
                    vals.insert("Battery Temperature".to_string(), t_bat.to_string());
                    vals.insert("Battery Capacity".to_string(), soc.to_string());
                    vals.insert("Battery Power".to_string(), p_bat.to_string());
                }
            }
            sleep(Duration::from_millis(40)).await;

            // Block 2: PV1 & PV2 Voltages / Currents (39070..=39073 - 4 regs)
            let mut pv1_p = 0u32;
            let mut pv2_p = 0u32;
            if let Ok(pv) = ctx.read_holding_registers(39070, 4).await {
                if pv.len() >= 4 {
                    successful_reads += 1;
                    let v1 = (pv[0] as f64) / 10.0;
                    let i1 = (pv[1] as f64) / 100.0;
                    let v2 = (pv[2] as f64) / 10.0;
                    let i2 = (pv[3] as f64) / 100.0;
                    pv1_p = (v1 * i1).round() as u32;
                    pv2_p = (v2 * i2).round() as u32;

                    vals.insert("PV1 Voltage".to_string(), format!("{:.1}", v1));
                    vals.insert("PV1 Current".to_string(), format!("{:.2}", i1));
                    vals.insert("PV1 Power".to_string(), pv1_p.to_string());
                    vals.insert("PV2 Voltage".to_string(), format!("{:.1}", v2));
                    vals.insert("PV2 Current".to_string(), format!("{:.2}", i2));
                    vals.insert("PV2 Power".to_string(), pv2_p.to_string());
                }
            }
            sleep(Duration::from_millis(40)).await;

            // Block 3: Total PV Power (39118..=39119 - 2 regs)
            if let Ok(pv_tot) = ctx.read_holding_registers(39118, 2).await {
                if pv_tot.len() >= 2 {
                    successful_reads += 1;
                    let p_tot = (pv_tot[0] as u32) | ((pv_tot[1] as u32) << 16);
                    vals.insert("Solar Total Power".to_string(), p_tot.to_string());
                }
            } else {
                vals.insert("Solar Total Power".to_string(), (pv1_p + pv2_p).to_string());
            }
            sleep(Duration::from_millis(40)).await;

            // Block 4: Grid Voltages & Current (39123..=39127 - 5 regs)
            if let Ok(grid) = ctx.read_holding_registers(39123, 5).await {
                if grid.len() >= 5 {
                    successful_reads += 1;
                    let v_grid = (grid[0] as f64) / 10.0;
                    let i_grid_raw = (grid[3] as u32) | ((grid[4] as u32) << 16);
                    let i_grid = (i_grid_raw as i32 as f64) / 1000.0;

                    vals.insert("Grid Voltage".to_string(), format!("{:.1}", v_grid));
                    vals.insert("Inverter Current".to_string(), format!("{:.2}", i_grid));
                }
            }
            sleep(Duration::from_millis(40)).await;

            // Block 5: Inverter Active Power & Frequency (39134..=39139 - 6 regs)
            if let Ok(pwr) = ctx.read_holding_registers(39134, 6).await {
                if pwr.len() >= 6 {
                    successful_reads += 1;
                    let act_power_raw = (pwr[0] as u32) | ((pwr[1] as u32) << 16);
                    let act_power = act_power_raw as i32;
                    let freq = (pwr[5] as f64) / 100.0;

                    vals.insert("Inverter Power".to_string(), act_power.to_string());
                    vals.insert("Grid Frequency".to_string(), format!("{:.2}", freq));
                }
            }
            sleep(Duration::from_millis(40)).await;

            // Block 6: Energy Totals (39601..=39604 - 4 regs)
            if let Ok(energy) = ctx.read_holding_registers(39601, 4).await {
                if energy.len() >= 4 {
                    successful_reads += 1;
                    let pv_tot = ((energy[0] as u32 | ((energy[1] as u32) << 16)) as f64) / 100.0;
                    let pv_today = ((energy[2] as u32 | ((energy[3] as u32) << 16)) as f64) / 100.0;
                    vals.insert("Solar Total".to_string(), format!("{:.2}", pv_tot));
                    vals.insert("Solar Today".to_string(), format!("{:.2}", pv_today));
                    vals.insert("Energy Today".to_string(), format!("{:.2}", pv_today));
                }
            }
            sleep(Duration::from_millis(40)).await;

            // Block 7: Grid Import / Export Energy (39613..=39620 - 8 regs)
            if let Ok(grid_e) = ctx.read_holding_registers(39613, 8).await {
                if grid_e.len() >= 8 {
                    successful_reads += 1;
                    let exp_tot = ((grid_e[0] as u32 | ((grid_e[1] as u32) << 16)) as f64) / 100.0;
                    let exp_today =
                        ((grid_e[2] as u32 | ((grid_e[3] as u32) << 16)) as f64) / 100.0;
                    let imp_tot = ((grid_e[4] as u32 | ((grid_e[5] as u32) << 16)) as f64) / 100.0;
                    let imp_today =
                        ((grid_e[6] as u32 | ((grid_e[7] as u32) << 16)) as f64) / 100.0;

                    vals.insert("Feed In Energy".to_string(), format!("{:.2}", exp_tot));
                    vals.insert(
                        "Feed In Energy Today".to_string(),
                        format!("{:.2}", exp_today),
                    );
                    vals.insert("Consumed Energy".to_string(), format!("{:.2}", imp_tot));
                    vals.insert(
                        "Consumed Energy Today".to_string(),
                        format!("{:.2}", imp_today),
                    );
                }
            }
        }
        FoxessArchitecture::ClassicInput | FoxessArchitecture::ClassicHolding => {
            let is_input = arch == FoxessArchitecture::ClassicInput;

            // Block 1: PV1 & PV2 (11000..=11005 - 6 regs)
            if let Ok(pv) = read_classic_block(ctx, is_input, 11000, 6).await {
                if pv.len() >= 6 {
                    successful_reads += 1;
                    let v1 = (pv[0] as f64) / 10.0;
                    let i1 = (pv[1] as f64) / 10.0;
                    let p1 = pv[2] as u32;
                    let v2 = (pv[3] as f64) / 10.0;
                    let i2 = (pv[4] as f64) / 10.0;
                    let p2 = pv[5] as u32;

                    vals.insert("PV1 Voltage".to_string(), format!("{:.1}", v1));
                    vals.insert("PV1 Current".to_string(), format!("{:.1}", i1));
                    vals.insert("PV1 Power".to_string(), p1.to_string());
                    vals.insert("PV2 Voltage".to_string(), format!("{:.1}", v2));
                    vals.insert("PV2 Current".to_string(), format!("{:.1}", i2));
                    vals.insert("PV2 Power".to_string(), p2.to_string());
                    vals.insert("Solar Total Power".to_string(), (p1 + p2).to_string());
                }
            }
            sleep(Duration::from_millis(40)).await;

            // Block 2: Battery Power, Grid Metrics (11008..=11014 - 7 regs)
            if let Ok(grid) = read_classic_block(ctx, is_input, 11008, 7).await {
                if grid.len() >= 7 {
                    successful_reads += 1;
                    let bat_power = grid[0] as i16 as i32; // positive = charge, negative = discharge
                    let grid_v = (grid[1] as f64) / 10.0;
                    let inv_i = (grid[2] as i16 as f64) / 10.0;
                    let inv_p = grid[3] as i16 as i32;
                    let grid_freq = (grid[6] as f64) / 100.0;

                    vals.insert("Battery Power".to_string(), bat_power.to_string());
                    vals.insert("Grid Voltage".to_string(), format!("{:.1}", grid_v));
                    vals.insert("Inverter Current".to_string(), format!("{:.1}", inv_i));
                    vals.insert("Inverter Power".to_string(), inv_p.to_string());
                    vals.insert("Grid Frequency".to_string(), format!("{:.2}", grid_freq));
                }
            }
            sleep(Duration::from_millis(40)).await;

            // Block 3: Meter CT, Load, Temps (11021..=11025 - 5 regs)
            if let Ok(aux) = read_classic_block(ctx, is_input, 11021, 5).await {
                if aux.len() >= 5 {
                    successful_reads += 1;
                    let meter_ct = aux[0] as i16 as i32; // pos = import, neg = export
                    let load_p = aux[2] as u32;
                    let inv_temp = aux[3] as i16;
                    let amb_temp = aux[4] as i16;

                    vals.insert("Measured Power".to_string(), meter_ct.to_string());
                    vals.insert("Grid CT Power".to_string(), meter_ct.to_string());
                    vals.insert("Load Power".to_string(), load_p.to_string());
                    vals.insert("Inner Temp".to_string(), inv_temp.to_string());
                    vals.insert("Ambient Temp".to_string(), amb_temp.to_string());
                }
            }
            sleep(Duration::from_millis(40)).await;

            // Block 4: Battery Metrics (11035..=11037 - 3 regs)
            if let Ok(bat) = read_classic_block(ctx, is_input, 11035, 3).await {
                if bat.len() >= 3 {
                    successful_reads += 1;
                    let i_bat = (bat[0] as i16 as f64) / 10.0;
                    let soc = bat[1];
                    let v_bat = (bat[2] as f64) / 10.0;

                    vals.insert("Battery Current".to_string(), format!("{:.1}", i_bat));
                    vals.insert("Battery Capacity".to_string(), soc.to_string());
                    vals.insert("Battery Voltage".to_string(), format!("{:.1}", v_bat));
                }
            }
            sleep(Duration::from_millis(40)).await;

            // Block 5: Inverter State (11056 - 1 reg)
            if let Ok(st) = read_classic_block(ctx, is_input, 11056, 1).await {
                if !st.is_empty() {
                    successful_reads += 1;
                    let state_code = st[0];
                    let state_str = match state_code {
                        0 => "Waiting",
                        1 => "Checking",
                        2 => "On-Grid",
                        3 => "Fault",
                        4 => "Permanent Fault",
                        _ => "Unknown",
                    };
                    vals.insert("Inverter State".to_string(), state_str.to_string());
                    vals.insert("Run Mode".to_string(), state_code.to_string());
                }
            }
        }
    }

    if successful_reads == 0 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "No telemetry registers responded",
        ));
    }

    vals.insert("Requested Battery Power".to_string(), req_power.to_string());

    Ok(vals)
}
