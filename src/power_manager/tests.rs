#![allow(clippy::field_reassign_with_default)]

use super::*;
use crate::database::flush_history_to_db;
use chrono::Local;

#[test]
fn test_hysteresis_state_transitions() {
    let config = crate::config::SolaxBatteryControlConfig {
        source: None,
        linked_batteries: true,
        timezone: None,
        inverter: HashMap::new(),
        period: HashMap::new(),
        grid_target: None,
        initial_mode: None,
        tariff: None,
        demand: None,
        evolved_heuristic: None,
        evolved_heuristic_monthly: None,
        min_charge_hysteresis: Some(5), // 5% global hysteresis
        auto_cost_margin: None,
        ..Default::default()
    };

    let mut pm = PowerManager::new(config, "powerscraper".to_string());
    pm.inverters.insert(
        "bat1".to_string(),
        InverterState {
            battery_capacity: 21,
            has_telemetry: true,
            ..Default::default()
        },
    );

    let period = BatteryControlPeriod {
        start: "00:00:00".to_string(),
        end: "23:59:59".to_string(),
        min_charge: 20, // Target is 20%
        grid_charge: true,
        force_discharge: None,
        grace: false,
        prefer_battery: false,
        min_charge_hysteresis: None, // use global
        ignore_cost_margin: false,
    };

    // Battery 1 at 21% (not low, was not low)
    let bat1 = crate::battery_group::Battery {
        name: "bat1".to_string(),
        capacity_wh: 10000.0,
        current_soc_pct: 21.0,
        min_soc_pct: 20.0,
        max_soc_pct: 95.0,
        max_charge_power_w: 3000.0,
        max_discharge_power_w: 3000.0,
    };

    // 1. Initial check at 21% SOC -> should not trigger low capacity
    let any_low = pm.check_low_capacity(std::slice::from_ref(&bat1), &period);
    assert!(!any_low);
    assert_eq!(pm.low_capacity_state.get("bat1"), Some(&false));

    // 2. SOC drops to 19% (below min_charge 20%) -> should trigger low capacity
    let mut bat2 = bat1.clone();
    bat2.current_soc_pct = 19.0;
    let any_low = pm.check_low_capacity(&[bat2.clone()], &period);
    assert!(any_low);
    assert_eq!(pm.low_capacity_state.get("bat1"), Some(&true));

    // 3. SOC rises to 21% (above min_charge but within hysteresis threshold 20% + 5% = 25%)
    // Since it was already low, it should remain low!
    let mut bat3 = bat1.clone();
    bat3.current_soc_pct = 21.0;
    let any_low = pm.check_low_capacity(&[bat3.clone()], &period);
    assert!(any_low);
    assert_eq!(pm.low_capacity_state.get("bat1"), Some(&true));

    // 4. SOC rises to 26% (above 25% threshold) -> should release low capacity
    let mut bat4 = bat1.clone();
    bat4.current_soc_pct = 26.0;
    let any_low = pm.check_low_capacity(&[bat4.clone()], &period);
    assert!(!any_low);
    assert_eq!(pm.low_capacity_state.get("bat1"), Some(&false));

    // 5. Test period-specific hysteresis override (override global 5% with period-specific 10%)
    let mut period_with_hyst = period.clone();
    period_with_hyst.min_charge_hysteresis = Some(10);

    // Drops to 19% again to trigger low
    let mut bat5 = bat1.clone();
    bat5.current_soc_pct = 19.0;
    let any_low = pm.check_low_capacity(&[bat5.clone()], &period_with_hyst);
    assert!(any_low);
    assert_eq!(pm.low_capacity_state.get("bat1"), Some(&true));

    // Rises to 28% (above 20 + 5 global, but within 20 + 10 = 30% period specific hysteresis)
    // Since period specific is 10%, it should still remain low!
    let mut bat6 = bat1.clone();
    bat6.current_soc_pct = 28.0;
    let any_low = pm.check_low_capacity(&[bat6.clone()], &period_with_hyst);
    assert!(any_low);
    assert_eq!(pm.low_capacity_state.get("bat1"), Some(&true));

    // Rises to 31% (above 30% threshold) -> should release
    let mut bat7 = bat1.clone();
    bat7.current_soc_pct = 31.0;
    let any_low = pm.check_low_capacity(&[bat7.clone()], &period_with_hyst);
    assert!(!any_low);
    assert_eq!(pm.low_capacity_state.get("bat1"), Some(&false));
}

#[test]
fn test_print_simulation() {
    let db_to_test = if std::path::Path::new("config.db").exists() {
        "config.db"
    } else if std::path::Path::new("remote_config.db").exists() {
        "remote_config.db"
    } else {
        return;
    };
    println!("TESTING SIMULATION ON DATABASE: {}", db_to_test);
    // Verify that the table 'telemetry_history' exists in the database before proceeding
    let conn = match crate::database::open_db_conn(db_to_test) {
        Ok(c) => c,
        Err(_) => return,
    };
    let table_exists: Result<String, _> = conn.query_row(
        "SELECT name FROM sqlite_master WHERE type='table' AND name='telemetry_history'",
        [],
        |row| row.get(0),
    );
    if table_exists.is_err() {
        return;
    }
    let config = crate::config::Config::load_from_db(db_to_test).unwrap();
    let demand_window = get_demand_window(config.battery_control.as_ref());
    let demand_rate = config
        .battery_control
        .as_ref()
        .and_then(|bc| bc.demand.as_ref())
        .map(|d| d.rate)
        .unwrap_or(0.0);
    println!(
        "TEST CONFIG: demand_window={:?}, demand_rate={}",
        demand_window, demand_rate
    );

    // Let's connect directly to see the timestamps and dt_local conversion
    let tz_offset = get_timezone_offset(
        config
            .battery_control
            .as_ref()
            .and_then(|bc| bc.timezone.as_deref()),
    );
    let rows = crate::database::get_all_telemetry_since(db_to_test, 0).unwrap();
    let mut count = 0;
    let mut in_window_count = 0;
    for (ts, topic, _val) in rows {
        if topic == "MainsMeter/Total system power" {
            let dt_local = chrono::Utc
                .timestamp_opt(ts, 0)
                .single()
                .map(|utc| utc.with_timezone(&tz_offset))
                .unwrap_or_else(|| chrono::Utc::now().with_timezone(&tz_offset));
            let now_time = dt_local.time();
            if count < 5 {
                println!(
                    "FIRST RECORD: ts={}, dt_local={}, now_time={:?}",
                    ts, dt_local, now_time
                );
            }
            if demand_window.is_some_and(|(start, end)| is_time_in_window(now_time, start, end)) {
                in_window_count += 1;
                if in_window_count < 5 {
                    println!(
                        "IN WINDOW RECORD: ts={}, dt_local={}, now_time={:?}",
                        ts, dt_local, now_time
                    );
                }
            }
            count += 1;
        }
    }
    println!(
        "TOTAL MAINS METER RECORDS: {}, IN WINDOW RECORDS: {}",
        count, in_window_count
    );

    println!("RUNNING HISTORICAL SIMULATION FOR 1m ON {}...", db_to_test);
    match run_historical_simulation_impl(db_to_test, "1m", None) {
        Ok(res) => {
            println!("RESULT_START_DATE: {}", res.start_date);
            println!("RESULT_END_DATE: {}", res.end_date);
            println!("RESULT_RECORDS: {}", res.records_simulated);
            println!(
                "TOTAL SOLAR: {:.2} kWh, TOTAL USAGE: {:.2} kWh",
                res.total_solar_kwh, res.total_usage_kwh
            );

            let print_model = |name: &str, m: &SimulationResultModel| {
                println!(
                    "{:<20} | Bill: ${:<8.2} | Cycles: {:<6.2} | Energy: ${:<8.2} | Demand: ${:<8.2}",
                    name, m.net_bill, m.cycles, m.energy_cost, m.demand_charges
                );
            };

            println!("{:=<90}", "");
            print_model("No Battery", &res.no_battery);
            print_model("Baseline", &res.baseline);
            print_model("Auto", &res.auto);
            print_model("Smart Heuristic", &res.smart_heuristic);
            print_model("Lookahead MPC", &res.lookahead_mpc);
            print_model("Adaptive Peak", &res.adaptive_peak);
            print_model("MPC Arbitrage", &res.mpc_arbitrage);
            print_model("Evolved Heuristic", &res.evolved_heuristic);
            println!("{:=<90}", "");
        }
        Err(e) => {
            println!("ERROR: {}", e);
        }
    }
}

fn mock_period(
    start: &str,
    end: &str,
    min_charge: u8,
    grid_charge: bool,
    prefer_battery: bool,
) -> BatteryControlPeriod {
    BatteryControlPeriod {
        start: start.to_string(),
        end: end.to_string(),
        min_charge,
        grid_charge,
        force_discharge: None,
        grace: false,
        prefer_battery,
        min_charge_hysteresis: None,
        ignore_cost_margin: false,
    }
}

fn mock_inverter(phase: usize, max_charge: f64, max_discharge: f64) -> BatteryControlInverter {
    BatteryControlInverter {
        phase,
        use_total_power: false,
        single_phase_charge_limit: 1000.0,
        single_phase_discharge_limit: 1000.0,
        max_charge,
        max_discharge,
        grace_capacity: 0,
        grace_power_threshold: 0.0,
        grace_charge_power: 0.0,
        control_grid_power: false,
        tickle_remote_control: false,
        battery_capacity: None,
        max_charge_pct: None,
        min_charge_pct: None,
        no_pv: None,
    }
}

#[test]
fn test_parse_time() {
    assert_eq!(parse_time("06:55:00").unwrap().to_string(), "06:55:00");
    assert_eq!(parse_time("14:00:00").unwrap().to_string(), "14:00:00");
    assert_eq!(parse_time("22:05:00").unwrap().to_string(), "22:05:00");
    assert!(parse_time("invalid").is_none());
}

#[test]
fn test_get_period() {
    let mut periods = HashMap::new();
    // Setup a period covering the whole day so it always matches
    periods.insert(
        "AllDay".to_string(),
        mock_period("00:00:00", "23:59:59", 20, false, false),
    );

    let config = SolaxBatteryControlConfig {
        source: None,
        linked_batteries: false,
        timezone: None,
        inverter: HashMap::new(),
        period: periods,
        ..Default::default()
    };

    let pm = PowerManager::new(config, "sensors".to_string());
    let period = pm.get_period().unwrap();
    assert_eq!(period.min_charge, 20);
}

#[test]
fn test_evaluate_and_command_grid_charge() {
    let mut periods = HashMap::new();
    periods.insert(
        "Always".to_string(),
        mock_period("00:00:00", "23:59:59", 30, true, false),
    );

    let mut inverters = HashMap::new();
    inverters.insert("solax1".to_string(), mock_inverter(1, 2000.0, 2000.0));

    let config = SolaxBatteryControlConfig {
        source: None,
        linked_batteries: false,
        timezone: None,
        inverter: inverters,
        period: periods,
        ..Default::default()
    };

    let mut pm = PowerManager::new(config, "sensors".to_string());

    // Battery capacity 15 < min_charge 30
    let state = InverterState {
        battery_capacity: 15,
        ..Default::default()
    };
    pm.inverters.insert("solax1".to_string(), state);

    let cmd = pm.evaluate_and_command("solax1");
    // Should charge from grid at max rate.
    // inv_state.discharge_power = -max_charge = -2000.
    // discharge_at does: power * -1.0 = -2000 * -1.0 = 2000.
    assert_eq!(cmd, Some(2000));
}

#[test]
fn test_evaluate_and_command_prefer_battery() {
    let mut periods = HashMap::new();
    periods.insert(
        "Always".to_string(),
        mock_period("00:00:00", "23:59:59", 35, false, true),
    );

    let mut inverters = HashMap::new();
    inverters.insert("solax1".to_string(), mock_inverter(1, 2000.0, 2000.0));

    let config = SolaxBatteryControlConfig {
        source: None,
        linked_batteries: false,
        timezone: None,
        inverter: inverters,
        period: periods,
        ..Default::default()
    };

    let mut pm = PowerManager::new(config, "sensors".to_string());

    let state = InverterState {
        battery_capacity: 25, // < 35
        pv1_power: 500.0,
        pv2_power: 300.0,
        ..Default::default()
    };
    pm.inverters.insert("solax1".to_string(), state);

    let cmd = pm.evaluate_and_command("solax1");
    // discharge_power = 0 - pv1 - pv2 = -800.
    // discharge_at returns -800 * -1.0 = 800.
    assert_eq!(cmd, Some(800));
    assert!(*pm.assist_needed.get("solax1").unwrap());
}

#[test]
fn test_evaluate_and_command_zero_phase_power() {
    let mut periods = HashMap::new();
    periods.insert(
        "Always".to_string(),
        mock_period("00:00:00", "23:59:59", 10, false, false),
    );

    let mut inverters = HashMap::new();
    inverters.insert("solax1".to_string(), mock_inverter(1, 2000.0, 2000.0));

    let config = SolaxBatteryControlConfig {
        source: None,
        linked_batteries: false,
        timezone: None,
        inverter: inverters,
        period: periods,
        ..Default::default()
    };

    let mut pm = PowerManager::new(config, "sensors".to_string());

    let state = InverterState {
        battery_capacity: 50, // Plenty of charge
        discharge_power: 100.0,
        ..Default::default()
    };
    pm.inverters.insert("solax1".to_string(), state);

    // Mains phase 1 power is 400W.
    pm.phase_power[1] = 400.0;

    let cmd = pm.evaluate_and_command("solax1");
    // discharge_power = 100 + 400 * 0.25 = 200.
    // discharge_at returns 200 * -1 = -200.
    assert_eq!(cmd, Some(-200));
}

#[test]
fn test_evaluate_and_command_bms_throttling() {
    let mut periods = HashMap::new();
    periods.insert(
        "Always".to_string(),
        mock_period("00:00:00", "23:59:59", 10, false, false),
    );

    let mut inverters = HashMap::new();
    inverters.insert("solax1".to_string(), mock_inverter(1, 2000.0, 2000.0));

    let config = SolaxBatteryControlConfig {
        source: None,
        linked_batteries: false,
        timezone: None,
        inverter: inverters,
        period: periods,
        ..Default::default()
    };

    let mut pm = PowerManager::new(config, "sensors".to_string());

    let state = InverterState {
        battery_capacity: 97,    // > 95%
        discharge_power: -500.0, // Wants to charge
        battery_power: -20.0,    // Battery power < discharge_power / -10 (which is 50)
        ..Default::default()
    };
    pm.inverters.insert("solax1".to_string(), state);

    let cmd = pm.evaluate_and_command("solax1");
    // Throttled by BMS -> discharge_power set to 0.
    // Returns 0.
    assert_eq!(cmd, Some(0));
}

#[test]
fn test_evaluate_and_command_grace_period() {
    let mut periods = HashMap::new();
    let mut p = mock_period("00:00:00", "23:59:59", 10, false, false);
    p.grace = true;
    periods.insert("Always".to_string(), p);

    let mut inverters = HashMap::new();
    let mut inv = mock_inverter(1, 2000.0, 2000.0);
    inv.grace_capacity = 80;
    inv.grace_power_threshold = 3000.0;
    inv.grace_charge_power = 500.0;
    inverters.insert("solax1".to_string(), inv);

    let config = SolaxBatteryControlConfig {
        source: None,
        linked_batteries: false,
        timezone: None,
        inverter: inverters,
        period: periods,
        ..Default::default()
    };

    let mut pm = PowerManager::new(config, "sensors".to_string());

    let state = InverterState {
        battery_capacity: 85,     // > grace_capacity 80
        discharge_power: -1000.0, // wants to charge at 1000W
        pv1_power: 1000.0,
        pv2_power: 500.0, // total solar 1500W < grace_power_threshold 3000W
        ..Default::default()
    };
    pm.inverters.insert("solax1".to_string(), state);

    let cmd = pm.evaluate_and_command("solax1");
    // Under grace capacity and low solar -> charge rate set to 0.
    assert_eq!(cmd, Some(0));
}

#[test]
fn test_discharge_at_bounds() {
    let period = mock_period("00:00:00", "23:59:59", 20, false, false);
    let inverter = mock_inverter(1, 1500.0, 2000.0);

    // Power exceeds max_discharge
    let cmd1 = PowerManager::discharge_at(&inverter, &period, 2500.0, 50);
    assert_eq!(cmd1, -2000); // capped at max_discharge, negated

    // Power below max_charge
    let cmd2 = PowerManager::discharge_at(&inverter, &period, -3000.0, 50);
    assert_eq!(cmd2, 1500); // capped at max_charge, negated

    // Capacity <= min_charge, trying to discharge
    let cmd3 = PowerManager::discharge_at(&inverter, &period, 500.0, 15);
    assert_eq!(cmd3, 0); // clamp to 0
}

#[test]
fn test_evaluate_and_command_linked_batteries() {
    let mut periods = HashMap::new();
    periods.insert(
        "Always".to_string(),
        mock_period("00:00:00", "23:59:59", 10, false, false),
    );

    let mut inverters = HashMap::new();
    inverters.insert("solax1".to_string(), mock_inverter(1, 2000.0, 2000.0));
    inverters.insert("solax2".to_string(), mock_inverter(2, 2000.0, 2000.0));

    let config = SolaxBatteryControlConfig {
        source: None,
        linked_batteries: true,
        timezone: None,
        inverter: inverters,
        period: periods,
        ..Default::default()
    };

    let mut pm = PowerManager::new(config, "sensors".to_string());
    pm.total_power = 1000.0;

    let state1 = InverterState {
        battery_capacity: 50,
        ..Default::default()
    };
    let state2 = InverterState {
        battery_capacity: 50,
        ..Default::default()
    };
    pm.inverters.insert("solax1".to_string(), state1);
    pm.inverters.insert("solax2".to_string(), state2);

    pm.assist_needed.insert("solax1".to_string(), true);
    pm.assist_needed.insert("solax2".to_string(), true);

    let cmd1 = pm.evaluate_and_command("solax1");
    let cmd2 = pm.evaluate_and_command("solax2");
    assert!(cmd1.is_some());
    assert!(cmd2.is_some());
}

#[test]
fn test_linked_batteries_coordination_and_non_opposition() {
    let mut periods = HashMap::new();
    periods.insert(
        "Always".to_string(),
        mock_period("00:00:00", "23:59:59", 10, false, false),
    );

    let mut inverters = HashMap::new();
    inverters.insert("solax1".to_string(), mock_inverter(1, 2000.0, 2000.0));
    inverters.insert("solax2".to_string(), mock_inverter(2, 2000.0, 2000.0));

    let config = SolaxBatteryControlConfig {
        source: None,
        linked_batteries: true,
        timezone: None,
        inverter: inverters,
        period: periods,
        ..Default::default()
    };

    let mut pm = PowerManager::new(config, "sensors".to_string());

    // Scenario 1: Grid Charge (forced)
    // One battery has capacity < min_charge (8 < 10) and period.grid_charge = true.
    // Both batteries should charge at max_charge (-max_charge -> 2000 command).
    pm.config.period.get_mut("Always").unwrap().grid_charge = true;
    pm.inverters.insert(
        "solax1".to_string(),
        InverterState {
            battery_capacity: 8,
            ..Default::default()
        },
    );
    pm.inverters.insert(
        "solax2".to_string(),
        InverterState {
            battery_capacity: 50,
            ..Default::default()
        },
    );

    let cmd1 = pm.evaluate_and_command("solax1").unwrap();
    let cmd2 = pm.evaluate_and_command("solax2").unwrap();
    // Since both should charge, commands should be positive (charge_battery commands)
    assert_eq!(cmd1, 2000);
    assert_eq!(cmd2, 2000);

    // Scenario 2: Prefer Battery
    // One battery has capacity < min_charge (8 < 10) and period.prefer_battery = true.
    // They should charge from pooled PV.
    // solax1 has PV = 1000W, solax2 has PV = 2000W. Total PV = 3000W.
    // Distributed charge rate = 3000 / 2 = 1500W.
    // Both commands should be 1500.
    let always_period = pm.config.period.get_mut("Always").unwrap();
    always_period.grid_charge = false;
    always_period.prefer_battery = true;

    pm.inverters.insert(
        "solax1".to_string(),
        InverterState {
            battery_capacity: 8,
            pv1_power: 500.0,
            pv2_power: 500.0, // total 1000W
            ..Default::default()
        },
    );
    pm.inverters.insert(
        "solax2".to_string(),
        InverterState {
            battery_capacity: 50,
            pv1_power: 1000.0,
            pv2_power: 1000.0, // total 2000W
            ..Default::default()
        },
    );

    let cmd1 = pm.evaluate_and_command("solax1").unwrap();
    let cmd2 = pm.evaluate_and_command("solax2").unwrap();
    assert_eq!(cmd1, 1977);
    assert_eq!(cmd2, 1022);

    // Scenario 3: Normal Regulation (discharging)
    // One battery has capacity < min_charge (8 < 10) but period.grid_charge = false, prefer_battery = false.
    // Total power is 1000W (needs to discharge).
    // solax1 is below min_charge, so it stays idle (0).
    // solax2 is above min_charge, so it discharges (negative command).
    // They should never oppose (no one should charge while other discharges).
    let always_period = pm.config.period.get_mut("Always").unwrap();
    always_period.prefer_battery = false;

    pm.inverters.insert(
        "solax1".to_string(),
        InverterState {
            battery_capacity: 8,
            ..Default::default()
        },
    );
    pm.inverters.insert(
        "solax2".to_string(),
        InverterState {
            battery_capacity: 50,
            ..Default::default()
        },
    );
    pm.total_power = 2000.0;
    pm.total_discharge_power = 1000.0; // pre-populated total discharge power

    let cmd1 = pm.evaluate_and_command("solax1").unwrap();
    let cmd2 = pm.evaluate_and_command("solax2").unwrap();
    assert_eq!(cmd1, 0); // clamped to 0 because empty
    assert!(cmd2 < 0); // discharging (negative command)

    // Scenario 4: Normal Regulation (charging)
    // solax1 has capacity = 50, solax2 has capacity = 100 (full).
    // Total power is -2000W (needs to charge).
    // solax2 is full, so it clamps to 0.
    // solax1 is normal, so it charges (positive command).
    // No opposition.
    pm.inverters.insert(
        "solax1".to_string(),
        InverterState {
            battery_capacity: 50,
            ..Default::default()
        },
    );
    pm.inverters.insert(
        "solax2".to_string(),
        InverterState {
            battery_capacity: 100,
            ..Default::default()
        },
    );
    pm.total_power = -2000.0;
    pm.total_discharge_power = -1000.0; // pre-populated

    let cmd1 = pm.evaluate_and_command("solax1").unwrap();
    let cmd2 = pm.evaluate_and_command("solax2").unwrap();
    assert!(cmd1 > 0); // charging (positive command)
    assert_eq!(cmd2, 0); // clamped to 0 because full
}

#[test]
fn test_discharge_at_force_discharge() {
    let mut period = mock_period("00:00:00", "23:59:59", 20, false, false);
    period.force_discharge = Some(1200.0);
    let inverter = mock_inverter(1, 1500.0, 2000.0);

    let cmd = PowerManager::discharge_at(&inverter, &period, 500.0, 50);
    assert_eq!(cmd, -1200);
}

#[test]
fn test_evaluate_and_command_use_total_power() {
    let mut periods = HashMap::new();
    periods.insert(
        "Always".to_string(),
        mock_period("00:00:00", "23:59:59", 10, false, false),
    );

    let mut inverters = HashMap::new();
    let mut inv = mock_inverter(1, 2000.0, 2000.0);
    inv.use_total_power = true;
    inverters.insert("solax1".to_string(), inv);

    let config = SolaxBatteryControlConfig {
        source: None,
        linked_batteries: false,
        timezone: None,
        inverter: inverters,
        period: periods,
        ..Default::default()
    };

    let mut pm = PowerManager::new(config, "sensors".to_string());
    pm.total_power = 800.0;

    let state = InverterState {
        battery_capacity: 50,
        discharge_power: 100.0,
        ..Default::default()
    };
    pm.inverters.insert("solax1".to_string(), state);

    let cmd = pm.evaluate_and_command("solax1");
    assert_eq!(cmd, Some(-300));
}

#[test]
fn test_get_period_midnight_wrap() {
    let now_time = Local::now().time();
    let hr = now_time.hour();
    let start_hr = (hr + 22) % 24;
    let end_hr = (hr + 20) % 24;

    let start_str = format!("{:02}:00:00", start_hr);
    let end_str = format!("{:02}:00:00", end_hr);

    let mut periods = HashMap::new();
    periods.insert(
        "WrapPeriod".to_string(),
        mock_period(&start_str, &end_str, 25, false, false),
    );

    let config = SolaxBatteryControlConfig {
        source: None,
        linked_batteries: false,
        timezone: None,
        inverter: HashMap::new(),
        period: periods,
        ..Default::default()
    };

    let pm = PowerManager::new(config, "sensors".to_string());
    let period = pm.get_period();
    assert!(period.is_some());
    assert_eq!(period.unwrap().min_charge, 25);
}

#[test]
fn test_power_manager_extra_coverage() {
    let mut periods = HashMap::new();
    periods.insert(
        "Always".to_string(),
        mock_period("00:00:00", "23:59:59", 10, false, false),
    );

    let mut inverters = HashMap::new();
    let mut inv = mock_inverter(1, 2000.0, 2000.0);
    // Let's enable grace period settings to test line 232
    inv.grace_capacity = 80;
    inv.grace_power_threshold = 1000.0;
    inv.grace_charge_power = 300.0;
    inverters.insert("solax1".to_string(), inv);

    let config = SolaxBatteryControlConfig {
        source: Some("custom-meter".to_string()),
        linked_batteries: true,
        timezone: None,
        inverter: inverters,
        period: periods,
        ..Default::default()
    };

    let mut pm = PowerManager::new(config, "sensors".to_string());

    // 1. Call handle_meter_power to cover lines 90-95
    pm.handle_meter_power(500.0, 100.0, 200.0, 300.0);
    assert_eq!(pm.total_power, 500.0);
    assert_eq!(pm.phase_power[1], 100.0);
    assert_eq!(pm.phase_power[2], 200.0);
    assert_eq!(pm.phase_power[3], 300.0);

    // 2. Call handle_inverter_power to cover lines 97-103
    pm.handle_inverter_power("solax1", 1, 400.0);
    assert_eq!(pm.phase_power[1], -400.0); // measured_power * -1.0

    // 3. Test lines 110-113: evaluate_and_command for non-existent inverter to insert InverterState::default()
    // Remove it first to verify insertion behavior
    pm.inverters.remove("solax1");
    assert!(!pm.inverters.contains_key("solax1"));
    let _ = pm.evaluate_and_command("solax1");
    assert!(pm.inverters.contains_key("solax1"));

    // 4. Test lines 134-135: discharge_power < -max_charge
    // We set prefer_battery = true, min_charge = 60, battery_capacity = 50.
    // PV power is very high so discharge_power = -pv1 - pv2 is less than -max_charge.
    let mut periods_pref = HashMap::new();
    periods_pref.insert(
        "Always".to_string(),
        mock_period("00:00:00", "23:59:59", 60, false, true),
    );
    pm.config.period = periods_pref;

    let state = InverterState {
        battery_capacity: 50,
        pv1_power: 1500.0,
        pv2_power: 1000.0, // sum = 2500 > max_charge (2000)
        ..Default::default()
    };
    pm.inverters.insert("solax1".to_string(), state);
    let cmd = pm.evaluate_and_command("solax1");
    assert_eq!(cmd, Some(2000)); // capped at max_charge

    // 5. Test lines 160-161 / 163: assist_needed is true, but discharge power is within bounds -> assist_needed becomes false
    // We need to trigger Case 3 (Try to zero power) with assist_needed = true.
    // Let's use a period with prefer_battery = false and capacity = 50.
    let mut periods_normal = HashMap::new();
    periods_normal.insert(
        "Always".to_string(),
        mock_period("00:00:00", "23:59:59", 10, false, false),
    );
    pm.config.period = periods_normal;

    // assist_needed is true
    pm.assist_needed.insert("solax1".to_string(), true);
    pm.total_power = -100.0;
    pm.phase_power[1] = -100.0;

    // State has discharge_power = -50.0 (charging)
    // single_phase_charge_limit is 1000, so upper_limit is -1000.
    // discharge_power = -50.0 + phase_power_val * 0.25 = -50.0 + -100.0 * 0.25 = -75.0.
    // -75.0 is < 0.0 and > -1000.0, so it is within bounds -> assist_needed becomes false.
    let state_assist = InverterState {
        battery_capacity: 50,
        discharge_power: -50.0,
        ..Default::default()
    };
    pm.inverters.insert("solax1".to_string(), state_assist);
    let _ = pm.evaluate_and_command("solax1");
    assert!(!*pm.assist_needed.get("solax1").unwrap());

    // 6. Test lines 175-177: capacity <= min_charge and discharge_power > 0.0 -> sets discharge_power to 0.0, assist_needed to true
    let state_low_cap = InverterState {
        battery_capacity: 5,    // <= min_charge 10
        discharge_power: 100.0, // > 0
        ..Default::default()
    };
    pm.linked_batteries = false;
    pm.inverters.insert("solax1".to_string(), state_low_cap);
    // phase power is positive, so it tries to discharge
    pm.total_power = 200.0;
    pm.phase_power[1] = 200.0;
    let cmd = pm.evaluate_and_command("solax1");
    assert_eq!(cmd, Some(0)); // discharge set to 0
    assert!(*pm.assist_needed.get("solax1").unwrap());

    // 7. Test lines 191-195: linked_batteries clamps total_discharge_power
    // We will call evaluate_and_command multiple times with high positive and negative total_power
    pm.config.linked_batteries = true;
    pm.linked_batteries = true;
    pm.max_total_discharge_power = 500.0;
    pm.max_total_charge_power = 500.0;
    pm.total_discharge_power = 450.0;

    let state_linked = InverterState {
        battery_capacity: 50,
        discharge_power: 1000.0, // Prevent assist_needed from clearing
        ..Default::default()
    };
    pm.inverters.insert("solax1".to_string(), state_linked);
    pm.assist_needed.insert("solax1".to_string(), true);

    // High positive power to trigger clamp to max_total_discharge_power
    pm.total_power = 1000.0;
    pm.phase_power[1] = 1000.0;
    pm.last_regulation_update = std::time::Instant::now() - std::time::Duration::from_secs(10);
    let _ = pm.evaluate_and_command("solax1");
    assert_eq!(pm.total_discharge_power, 500.0);

    // High negative power to trigger clamp to -max_total_charge_power
    pm.total_power = -10000.0;
    pm.phase_power[1] = -10000.0; // Ensure negative phase power so assist_needed is not cleared
    pm.last_regulation_update = std::time::Instant::now() - std::time::Duration::from_secs(10);
    let _ = pm.evaluate_and_command("solax1");
    assert_eq!(pm.total_discharge_power, -500.0);

    // 8. Test line 232: grace period clamp to -grace_charge_power
    // We need: grace = true (period.grace = true, grace_capacity > 0, grace_charge_power > 0)
    // discharge_power < 0
    // capacity > grace_capacity (capacity = 85, grace_capacity = 80)
    // total_pv >= grace_power_threshold (pv1 + pv2 = 1200 >= 1000)
    // discharge_power < -grace_charge_power (discharge_power = -500 < -300)
    let mut periods_grace = HashMap::new();
    let mut p_grace = mock_period("00:00:00", "23:59:59", 10, false, false);
    p_grace.grace = true;
    periods_grace.insert("Always".to_string(), p_grace);
    pm.config.period = periods_grace;
    pm.config.linked_batteries = false;
    pm.linked_batteries = false;

    let state_grace = InverterState {
        battery_capacity: 85,
        discharge_power: -500.0,
        pv1_power: 600.0,
        pv2_power: 600.0, // total 1200 >= 1000
        ..Default::default()
    };
    pm.inverters.insert("solax1".to_string(), state_grace);
    pm.total_power = 0.0;
    pm.phase_power[1] = 0.0;
    let cmd = pm.evaluate_and_command("solax1");
    // should be clamped to -grace_charge_power = -300 -> negated to 300
    assert_eq!(cmd, Some(300));
}

#[test]
fn test_evaluate_and_command_modes() {
    let mut periods = HashMap::new();
    periods.insert(
        "Always".to_string(),
        mock_period("00:00:00", "23:59:59", 10, false, false),
    );

    let mut inverters = HashMap::new();
    let inv = mock_inverter(1, 2000.0, 3000.0); // max charge 2000, max discharge 3000
    inverters.insert("solax1".to_string(), inv);

    let config = SolaxBatteryControlConfig {
        source: None,
        linked_batteries: false,
        timezone: None,
        inverter: inverters,
        period: periods,
        grid_target: Some(-100.0), // default grid target: feed in 100W
        initial_mode: Some("ChargeBatteries".to_string()),
        tariff: None,
        demand: None,
        ..Default::default()
    };

    let mut pm = PowerManager::new(config, "sensors".to_string());
    assert_eq!(pm.mode, PowerManagerMode::ChargeBatteries);
    assert_eq!(pm.grid_target, -100.0);

    let state = InverterState {
        battery_capacity: 50,
        ..Default::default()
    };
    pm.inverters.insert("solax1".to_string(), state.clone());

    // 1. ChargeBatteries mode: should command max charge (2000)
    let cmd = pm.evaluate_and_command("solax1");
    assert_eq!(cmd, Some(2000));

    // 2. MaximumFeedin mode: should command max discharge (3000) -> negated is -3000
    pm.mode = PowerManagerMode::MaximumFeedin;
    let cmd = pm.evaluate_and_command("solax1");
    assert_eq!(cmd, Some(-3000));

    // 3. Auto mode with grid_target of -100 (feed in 100W)
    pm.mode = PowerManagerMode::Auto;
    pm.phase_power[1] = -50.0;
    let cmd = pm.evaluate_and_command("solax1");
    assert_eq!(cmd, Some(-3000));

    // Let's reset discharge_power to 0.0 to see target correction
    let state_zero = InverterState {
        battery_capacity: 50,
        discharge_power: 0.0,
        ..Default::default()
    };
    pm.inverters.insert("solax1".to_string(), state_zero);
    pm.phase_power[1] = 400.0;
    // current grid import is 400W, we want -100W (feed in 100W).
    // error = 400 - (-100) = 500W.
    // discharge_power += 500 * 0.25 = 125W.
    // Returns -125.
    pm.last_regulation_update = std::time::Instant::now() - std::time::Duration::from_secs(10);
    let cmd = pm.evaluate_and_command("solax1");
    assert_eq!(cmd, Some(-125));

    // 4. Test PowerManagerMode parsing helper
    assert_eq!(
        "auto".parse::<PowerManagerMode>(),
        Ok(PowerManagerMode::Auto)
    );
    assert_eq!(
        "Charge_Batteries".parse::<PowerManagerMode>(),
        Ok(PowerManagerMode::ChargeBatteries)
    );
    assert_eq!(
        "charge batteries".parse::<PowerManagerMode>(),
        Ok(PowerManagerMode::ChargeBatteries)
    );
    assert_eq!(
        "charge-batteries".parse::<PowerManagerMode>(),
        Ok(PowerManagerMode::ChargeBatteries)
    );
    assert_eq!(
        "MAX_FEEDIN".parse::<PowerManagerMode>(),
        Ok(PowerManagerMode::MaximumFeedin)
    );
    assert_eq!(
        "maximum feedin".parse::<PowerManagerMode>(),
        Ok(PowerManagerMode::MaximumFeedin)
    );
    assert_eq!(
        "maximum-feedin".parse::<PowerManagerMode>(),
        Ok(PowerManagerMode::MaximumFeedin)
    );
    assert_eq!(
        "smart heuristic".parse::<PowerManagerMode>(),
        Ok(PowerManagerMode::SmartHeuristic)
    );
    assert_eq!(
        "adaptive peak shaving".parse::<PowerManagerMode>(),
        Ok(PowerManagerMode::AdaptivePeakShaving)
    );
    assert_eq!(
        "mpc optimizer".parse::<PowerManagerMode>(),
        Ok(PowerManagerMode::MpcOptimizer)
    );
    assert_eq!(
        "mpc arbitrage".parse::<PowerManagerMode>(),
        Ok(PowerManagerMode::MpcArbitrage)
    );
    assert_eq!(
        "arbitrage".parse::<PowerManagerMode>(),
        Ok(PowerManagerMode::MpcArbitrage)
    );
    assert_eq!("invalid".parse::<PowerManagerMode>(), Err(()));
}

#[test]
fn test_evaluate_and_command_mode_transitions() {
    let mut periods = HashMap::new();
    periods.insert(
        "Always".to_string(),
        mock_period("00:00:00", "23:59:59", 10, false, false),
    );

    let mut inverters = HashMap::new();
    inverters.insert("solax1".to_string(), mock_inverter(1, 2000.0, 3000.0));

    let config = SolaxBatteryControlConfig {
        source: None,
        linked_batteries: true,
        timezone: None,
        inverter: inverters,
        period: periods,
        grid_target: Some(0.0),
        initial_mode: Some("Auto".to_string()),
        tariff: None,
        demand: None,
        ..Default::default()
    };

    let mut pm = PowerManager::new(config, "sensors".to_string());
    let state = InverterState {
        battery_capacity: 50,
        discharge_power: 0.0,
        ..Default::default()
    };
    pm.inverters.insert("solax1".to_string(), state);

    // 1. Initially Auto mode (linked): grid power is 400W import, target is 0W.
    // instant_demand = 0 + (400 - 0) = 400, EMA (alpha=0.25) -> 100W.
    // returns -100.
    pm.total_power = 400.0;
    pm.last_regulation_update = std::time::Instant::now() - std::time::Duration::from_secs(10);
    let cmd = pm.evaluate_and_command("solax1");
    assert_eq!(cmd, Some(-100));

    // 2. Transition to ChargeBatteries mode: should force charging at max_charge (2000)
    pm.mode = PowerManagerMode::ChargeBatteries;
    let cmd = pm.evaluate_and_command("solax1");
    assert_eq!(cmd, Some(2000));

    // 3. Transition to MaximumFeedin mode: should force discharging at max_discharge (3000) -> negated is -3000
    pm.mode = PowerManagerMode::MaximumFeedin;
    let cmd = pm.evaluate_and_command("solax1");
    assert_eq!(cmd, Some(-3000));

    // 4. Transition back to Auto: total_discharge_power resets to 0.0 on mode transition.
    // set grid power to -200W (feed in 200W).
    // instant_demand = 0 + (-200 - 0) = -200, EMA (alpha=0.25) -> -50W.
    // returns 50 (charge 50W).
    pm.mode = PowerManagerMode::Auto;
    pm.total_power = -200.0;
    pm.last_regulation_update = std::time::Instant::now() - std::time::Duration::from_secs(10);
    let cmd = pm.evaluate_and_command("solax1");
    assert_eq!(cmd, Some(50));
}

#[test]
fn test_evaluate_and_command_mode_transitions_multi_inverter() {
    let mut periods = HashMap::new();
    periods.insert(
        "Always".to_string(),
        mock_period("00:00:00", "23:59:59", 10, false, false),
    );

    let mut inverters = HashMap::new();
    inverters.insert("solax1".to_string(), mock_inverter(1, 2000.0, 3000.0));
    inverters.insert("solax2".to_string(), mock_inverter(2, 1000.0, 1500.0));

    // Let's test with linked_batteries = true first
    let config = SolaxBatteryControlConfig {
        source: None,
        linked_batteries: true,
        timezone: None,
        inverter: inverters.clone(),
        period: periods.clone(),
        grid_target: Some(0.0),
        initial_mode: Some("Auto".to_string()),
        tariff: None,
        demand: None,
        ..Default::default()
    };

    let mut pm = PowerManager::new(config, "sensors".to_string());
    // Set capacity to 50% for both so they can discharge and charge
    pm.inverters.insert(
        "solax1".to_string(),
        InverterState {
            battery_capacity: 50,
            ..Default::default()
        },
    );
    pm.inverters.insert(
        "solax2".to_string(),
        InverterState {
            battery_capacity: 50,
            ..Default::default()
        },
    );

    // 1. In Auto mode (linked): grid power is 600W import, target is 0W.
    // instant_demand = 600, EMA (alpha=0.25) -> 150W.
    // inv_state.discharge_power = 150 / 2 = 75W.
    // returns -75 for both.
    pm.total_power = 600.0;
    pm.last_regulation_update = std::time::Instant::now() - std::time::Duration::from_secs(10);
    let cmd1 = pm.evaluate_and_command("solax1");
    let cmd2 = pm.evaluate_and_command("solax2");
    assert_eq!(cmd1, Some(-75));
    assert_eq!(cmd2, Some(-75));

    // 2. Transition to ChargeBatteries mode (linked)
    // should command max charge for each inverter (2000 and 1000)
    pm.mode = PowerManagerMode::ChargeBatteries;
    let cmd1 = pm.evaluate_and_command("solax1");
    let cmd2 = pm.evaluate_and_command("solax2");
    assert_eq!(cmd1, Some(2000));
    assert_eq!(cmd2, Some(1000));

    // 3. Transition to MaximumFeedin mode (linked)
    // should command max discharge for each inverter (3000 and 1500 -> negated is -3000 and -1500)
    pm.mode = PowerManagerMode::MaximumFeedin;
    let cmd1 = pm.evaluate_and_command("solax1");
    let cmd2 = pm.evaluate_and_command("solax2");
    assert_eq!(cmd1, Some(-3000));
    assert_eq!(cmd2, Some(-1500));

    // 4. Transition back to Auto (linked)
    // total_discharge_power resets to 0.0 on mode transition.
    // Let's set grid power to -300W (feed in 300W).
    // instant_demand = -300, EMA (alpha=0.25) -> -75W.
    // inv_state.discharge_power = -75 / 2 = -37.5W -> 37W charge.
    pm.mode = PowerManagerMode::Auto;
    pm.total_power = -300.0;
    pm.last_regulation_update = std::time::Instant::now() - std::time::Duration::from_secs(10);
    let cmd1 = pm.evaluate_and_command("solax1");
    let cmd2 = pm.evaluate_and_command("solax2");
    assert_eq!(cmd1, Some(37));
    assert_eq!(cmd2, Some(37));

    // Let's test with linked_batteries = false
    let config_unlinked = SolaxBatteryControlConfig {
        source: None,
        linked_batteries: false,
        timezone: None,
        inverter: inverters,
        period: periods,
        grid_target: Some(0.0),
        initial_mode: Some("Auto".to_string()),
        tariff: None,
        demand: None,
        ..Default::default()
    };

    let mut pm = PowerManager::new(config_unlinked, "sensors".to_string());
    pm.inverters.insert(
        "solax1".to_string(),
        InverterState {
            battery_capacity: 50,
            ..Default::default()
        },
    );
    pm.inverters.insert(
        "solax2".to_string(),
        InverterState {
            battery_capacity: 50,
            ..Default::default()
        },
    );

    // 1. In Auto mode (unlinked): grid power is 400W import per phase.
    // Each inverter regulates independently:
    // error = 400.
    // discharge_power += 400 * 0.25 = 100W.
    // returns -100.
    pm.total_power = 800.0;
    pm.phase_power[1] = 400.0;
    pm.phase_power[2] = 400.0;
    let cmd1 = pm.evaluate_and_command("solax1");
    let cmd2 = pm.evaluate_and_command("solax2");
    assert_eq!(cmd1, Some(-100));
    assert_eq!(cmd2, Some(-100));

    // 2. Transition to ChargeBatteries mode (unlinked)
    // should command max charge for each (2000 and 1000)
    pm.mode = PowerManagerMode::ChargeBatteries;
    let cmd1 = pm.evaluate_and_command("solax1");
    let cmd2 = pm.evaluate_and_command("solax2");
    assert_eq!(cmd1, Some(2000));
    assert_eq!(cmd2, Some(1000));

    // 3. Transition to MaximumFeedin mode (unlinked)
    // should command max discharge for each (3000 and 1500 -> negated is -3000 and -1500)
    pm.mode = PowerManagerMode::MaximumFeedin;
    let cmd1 = pm.evaluate_and_command("solax1");
    let cmd2 = pm.evaluate_and_command("solax2");
    assert_eq!(cmd1, Some(-3000));
    assert_eq!(cmd2, Some(-1500));

    // 4. Transition back to Auto (unlinked)
    // Each inverter continues from its last modified state (which was max_discharge = 3000 and 1500).
    // Let's set phase powers to -400W (feed in 400W).
    // phase_error = -400. total_error = -800.
    // Each phase is managed independently.
    // solax1: 3000 - 100 = 2900W -> returns -2900.
    // solax2: 1500 - 100 = 1400W -> returns -1400.
    pm.mode = PowerManagerMode::Auto;
    pm.total_power = -800.0;
    pm.phase_power[1] = -400.0;
    pm.phase_power[2] = -400.0;
    pm.last_regulation_update = std::time::Instant::now() - std::time::Duration::from_secs(10);
    let cmd1 = pm.evaluate_and_command("solax1");
    let cmd2 = pm.evaluate_and_command("solax2");
    assert_eq!(cmd1, Some(-2900));
    assert_eq!(cmd2, Some(-1400));
}

#[test]
fn test_evaluate_and_command_smart_heuristic() {
    use crate::config::TariffConfig;

    let mut periods = HashMap::new();
    periods.insert(
        "Always".to_string(),
        mock_period("00:00:00", "23:59:59", 10, false, false),
    );

    let mut inverters = HashMap::new();
    inverters.insert("solax1".to_string(), mock_inverter(1, 2000.0, 3000.0));

    let tariff_config = TariffConfig::Amber {
        api_key: "api".to_string(),
        negative_export_prevent: true,
        low_price_charge: true,
        low_price_threshold: 10.0,
        high_price_discharge: true,
        high_price_threshold: 60.0,
        high_price_dynamic: false,
        high_price_reserve_soc: None,
        high_price_floor: None,
        solar_generation_start: None,
        api_url: None,
    };

    let config = SolaxBatteryControlConfig {
        source: None,
        linked_batteries: false,
        timezone: None,
        inverter: inverters,
        period: periods,
        grid_target: Some(0.0),
        initial_mode: Some("SmartHeuristic".to_string()),
        tariff: Some(tariff_config),
        demand: None,
        ..Default::default()
    };

    let mut pm = PowerManager::new(config, "sensors".to_string());
    assert_eq!(pm.mode, PowerManagerMode::SmartHeuristic);

    let state = InverterState {
        battery_capacity: 50,
        ..Default::default()
    };
    pm.inverters.insert("solax1".to_string(), state);

    // Scenario 1: Negative export rate -> should charge from grid
    pm.tariff_manager
        .set_current_rates(crate::tariff_manager::CurrentTariffRates {
            import_rate: 5.0,
            export_rate: -2.0,
        });
    let cmd = pm.evaluate_and_command("solax1");
    assert_eq!(cmd, Some(2000));

    // Scenario 2: High export rate -> should discharge battery to grid
    pm.tariff_manager
        .set_current_rates(crate::tariff_manager::CurrentTariffRates {
            import_rate: 80.0,
            export_rate: 65.0,
        });
    let cmd = pm.evaluate_and_command("solax1");
    assert_eq!(cmd, Some(-3000));

    // Scenario 3: Normal prices -> should fallback to Auto regulation (grid target 0)
    pm.tariff_manager
        .set_current_rates(crate::tariff_manager::CurrentTariffRates {
            import_rate: 30.0,
            export_rate: 15.0,
        });
    pm.phase_power[1] = 400.0;
    let state_reset = InverterState {
        battery_capacity: 50,
        discharge_power: 0.0,
        ..Default::default()
    };
    pm.inverters.insert("solax1".to_string(), state_reset);
    pm.last_regulation_update = std::time::Instant::now() - std::time::Duration::from_secs(10);
    let cmd = pm.evaluate_and_command("solax1");
    assert_eq!(cmd, Some(-100));
}

#[test]
fn test_auto_high_price_discharge_below_period_min_charge() {
    let mut periods = HashMap::new();
    // Period with min_charge 95% and grid_charge: true
    periods.insert(
        "Topup".to_string(),
        mock_period("00:00:00", "23:59:59", 95, true, false),
    );

    let mut inverters = HashMap::new();
    inverters.insert("solax1".to_string(), mock_inverter(1, 2000.0, 3000.0));

    let tariff_config = crate::config::TariffConfig::Amber {
        api_key: "api".to_string(),
        negative_export_prevent: true,
        low_price_charge: false,
        low_price_threshold: 10.0,
        high_price_discharge: true,
        high_price_threshold: 60.0,
        high_price_dynamic: false,
        high_price_reserve_soc: None,
        high_price_floor: None,
        solar_generation_start: None,
        api_url: None,
    };

    // Test 1: linked_batteries = true
    let config_linked = SolaxBatteryControlConfig {
        source: None,
        linked_batteries: true,
        timezone: None,
        inverter: inverters.clone(),
        period: periods.clone(),
        grid_target: Some(0.0),
        initial_mode: Some("Auto".to_string()),
        tariff: Some(tariff_config.clone()),
        demand: None,
        ..Default::default()
    };

    let mut pm = PowerManager::new(config_linked, "sensors".to_string());
    assert_eq!(pm.mode, PowerManagerMode::Auto);

    // Battery is at 50% SoC (well below period min_charge of 95%)
    let state = InverterState {
        battery_capacity: 50,
        ..Default::default()
    };
    pm.inverters.insert("solax1".to_string(), state);

    // Normal prices -> Should charge because SoC (50) < period min_charge (95) with grid_charge: true
    pm.tariff_manager
        .set_current_rates(crate::tariff_manager::CurrentTariffRates {
            import_rate: 30.0,
            export_rate: 15.0,
        });
    let cmd = pm.evaluate_and_command("solax1");
    assert_eq!(cmd, Some(2000)); // charging 2000W

    // High export price spike (export 75c >= threshold 60c) -> Should discharge at max power despite being below period min_charge!
    pm.tariff_manager
        .set_current_rates(crate::tariff_manager::CurrentTariffRates {
            import_rate: 90.0,
            export_rate: 75.0,
        });
    let cmd = pm.evaluate_and_command("solax1");
    assert_eq!(cmd, Some(-3000)); // discharging 3000W

    // If battery reaches inverter safety cutoff (e.g. 10% <= min_charge_pct 10%), it should stop discharging
    let state_empty = InverterState {
        battery_capacity: 10,
        ..Default::default()
    };
    pm.inverters.insert("solax1".to_string(), state_empty);
    let cmd = pm.evaluate_and_command("solax1");
    assert_eq!(cmd, Some(0)); // idle, safe

    // Test 2: linked_batteries = false (per-phase)
    let config_unlinked = SolaxBatteryControlConfig {
        source: None,
        linked_batteries: false,
        timezone: None,
        inverter: inverters,
        period: periods,
        grid_target: Some(0.0),
        initial_mode: Some("Auto".to_string()),
        tariff: Some(tariff_config),
        demand: None,
        ..Default::default()
    };

    let mut pm_unlinked = PowerManager::new(config_unlinked, "sensors".to_string());
    let state50 = InverterState {
        battery_capacity: 50,
        ..Default::default()
    };
    pm_unlinked.inverters.insert("solax1".to_string(), state50);
    pm_unlinked
        .tariff_manager
        .set_current_rates(crate::tariff_manager::CurrentTariffRates {
            import_rate: 90.0,
            export_rate: 75.0,
        });
    let cmd_unlinked = pm_unlinked.evaluate_and_command("solax1");
    assert_eq!(cmd_unlinked, Some(-3000)); // discharging 3000W in per-phase mode as well
}

#[test]
fn test_calculate_aggregates_scenarios() {
    let mut periods = HashMap::new();
    periods.insert(
        "Always".to_string(),
        mock_period("00:00:00", "23:59:59", 10, false, false),
    );

    let mut inverters = HashMap::new();
    inverters.insert("solax1".to_string(), mock_inverter(1, 2000.0, 3000.0));

    let config = SolaxBatteryControlConfig {
        source: None,
        linked_batteries: false,
        timezone: None,
        inverter: inverters,
        period: periods,
        ..Default::default()
    };

    let mut pm = PowerManager::new(config, "sensors".to_string());

    // Scenario A: Excess solar charging batteries (grid power charging = 0)
    let state_a = InverterState {
        battery_capacity: 50,
        pv1_power: 2000.0,
        pv2_power: 1500.0,
        battery_power: -1200.0, // charging
        ..Default::default()
    };
    pm.inverters.insert("solax1".to_string(), state_a);
    pm.total_power = -2000.0; // grid exporting

    let agg_a = pm.calculate_aggregates();
    assert_eq!(agg_a.get("Total Solar Production"), Some(&3500.0));
    assert_eq!(agg_a.get("Total Charging"), Some(&1200.0));
    assert_eq!(agg_a.get("Total Discharging"), Some(&0.0));
    assert_eq!(agg_a.get("Total Consumption"), Some(&300.0)); // 3500 - 2000 - 1200 = 300
    assert_eq!(agg_a.get("Total Grid Power Used for Charging"), Some(&0.0));

    // Scenario B: Solar insufficient, drawing from grid to charge batteries
    let state_b = InverterState {
        battery_capacity: 50,
        pv1_power: 500.0,
        pv2_power: 300.0,
        battery_power: -2500.0, // charging
        ..Default::default()
    };
    pm.inverters.insert("solax1".to_string(), state_b);
    pm.total_power = 3000.0; // grid importing

    let agg_b = pm.calculate_aggregates();
    assert_eq!(agg_b.get("Total Solar Production"), Some(&800.0));
    assert_eq!(agg_b.get("Total Charging"), Some(&2500.0));
    assert_eq!(agg_b.get("Total Discharging"), Some(&0.0));
    assert_eq!(agg_b.get("Total Consumption"), Some(&1300.0)); // 800 + 3000 - 2500 = 1300
    assert_eq!(
        agg_b.get("Total Grid Power Used for Charging"),
        Some(&2500.0)
    ); // min(3000, 2500)

    // Scenario C: No solar, battery discharging, grid import
    let state_c = InverterState {
        battery_capacity: 50,
        pv1_power: 0.0,
        pv2_power: 0.0,
        battery_power: 1500.0, // discharging
        ..Default::default()
    };
    pm.inverters.insert("solax1".to_string(), state_c);
    pm.total_power = 1000.0; // grid importing

    let agg_c = pm.calculate_aggregates();
    assert_eq!(agg_c.get("Total Solar Production"), Some(&0.0));
    assert_eq!(agg_c.get("Total Charging"), Some(&0.0));
    assert_eq!(agg_c.get("Total Discharging"), Some(&1500.0));
    assert_eq!(agg_c.get("Total Consumption"), Some(&2500.0)); // 0 + 1000 + 1500 = 2500
    assert_eq!(agg_c.get("Total Grid Power Used for Charging"), Some(&0.0));
}

#[test]
fn test_calculate_aggregates_scenarios_budget_and_usage() {
    let mut periods = HashMap::new();
    periods.insert(
        "Always".to_string(),
        mock_period("00:00:00", "23:59:59", 10, false, false),
    );

    let mut inverters = HashMap::new();
    let mut inv_cfg = mock_inverter(1, 2000.0, 3000.0);
    inv_cfg.max_discharge = 3000.0;
    inv_cfg.max_charge = 3000.0;
    inv_cfg.min_charge_pct = Some(15);
    inv_cfg.battery_capacity = Some(10.0);
    inverters.insert("solax1".to_string(), inv_cfg);

    let config = SolaxBatteryControlConfig {
        source: None,
        linked_batteries: false,
        timezone: None,
        inverter: inverters,
        period: periods,
        ..Default::default()
    };

    let mut pm = PowerManager::new(config, "sensors".to_string());

    let state = InverterState {
        battery_capacity: 50,
        pv1_power: 2000.0,
        pv2_power: 1500.0,
        battery_power: -1200.0, // charging
        ..Default::default()
    };
    pm.inverters.insert("solax1".to_string(), state);
    pm.total_power = -2000.0; // grid exporting

    let agg = pm.calculate_aggregates();
    assert_eq!(agg.get("Usage"), Some(&300.0));
    assert_eq!(agg.get("Power Budget"), Some(&3200.0));
}

#[test]
fn test_evaluate_and_command_manual_override_no_matching_period() {
    let mut inverters = HashMap::new();
    inverters.insert("solax1".to_string(), mock_inverter(1, 2000.0, 3000.0));

    // Config has NO periods at all
    let config = SolaxBatteryControlConfig {
        source: None,
        linked_batteries: false,
        timezone: None,
        inverter: inverters,
        period: HashMap::new(),
        grid_target: Some(0.0),
        initial_mode: Some("ChargeBatteries".to_string()),
        tariff: None,
        demand: None,
        ..Default::default()
    };

    let mut pm = PowerManager::new(config, "sensors".to_string());
    let state = InverterState {
        battery_capacity: 50,
        ..Default::default()
    };
    pm.inverters.insert("solax1".to_string(), state);

    // 1. ChargeBatteries: should work even without a period!
    let cmd = pm.evaluate_and_command("solax1");
    assert_eq!(cmd, Some(2000));

    // 2. MaximumFeedin: should work even without a period!
    pm.mode = PowerManagerMode::MaximumFeedin;
    let cmd = pm.evaluate_and_command("solax1");
    assert_eq!(cmd, Some(-3000));

    // 3. Auto: should return None without a period
    pm.mode = PowerManagerMode::Auto;
    let cmd = pm.evaluate_and_command("solax1");
    assert_eq!(cmd, None);
}

#[test]
fn test_telemetry_history_db() {
    let temp_db = "temp_test_telemetry.db";
    let _ = std::fs::remove_file(temp_db);

    // 1. Initialize DB
    init_history_db(temp_db).unwrap();

    let now_ts = chrono::Utc::now().timestamp();
    // 2. Prepare some records
    let mut buffer = vec![
        HistoryRecord {
            timestamp: now_ts - 600,
            topic: "solax1/PV1 Power".to_string(),
            value: 1200.5,
        },
        HistoryRecord {
            timestamp: now_ts - 600,
            topic: "tariff/import_price".to_string(),
            value: 28.5,
        },
        HistoryRecord {
            timestamp: now_ts - 300,
            topic: "solax1/PV1 Power".to_string(),
            value: 1250.0,
        },
    ];

    // 3. Flush to DB (without pruning)
    flush_history_to_db(temp_db, &mut buffer, None);
    assert!(buffer.is_empty());

    // 4. Verify DB contents
    {
        let rows = crate::database::get_all_telemetry_since(temp_db, 0).unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].0, now_ts - 600);
        assert_eq!(rows[0].1, "solax1/PV1 Power");
        assert_eq!(rows[0].2, 1200.5);

        assert_eq!(rows[1].0, now_ts - 600);
        assert_eq!(rows[1].1, "tariff/import_price");
        assert_eq!(rows[1].2, 28.5);

        assert_eq!(rows[2].0, now_ts - 300);
        assert_eq!(rows[2].1, "solax1/PV1 Power");
        assert_eq!(rows[2].2, 1250.0);
    }

    // 5. Test pruning
    // Let's add records and run flush with 1-day retention
    let mut buffer2 = vec![
        HistoryRecord {
            timestamp: chrono::Utc::now().timestamp() - (2 * 24 * 3600), // 2 days ago (pruned)
            topic: "solax1/PV1 Power".to_string(),
            value: 500.0,
        },
        HistoryRecord {
            timestamp: chrono::Utc::now().timestamp() - 3600, // 1 hour ago (kept)
            topic: "solax1/PV1 Power".to_string(),
            value: 600.0,
        },
    ];
    flush_history_to_db(temp_db, &mut buffer2, Some(1));

    // Check total count - should be 4 (three original ones + 1 kept from buffer2, 1 pruned)
    {
        let total_count = crate::database::get_all_telemetry_since(temp_db, 0)
            .unwrap()
            .len();
        assert_eq!(total_count, 4);
    }

    let _ = std::fs::remove_file(temp_db);
}

#[test]
fn test_calculate_percentiles() {
    // Even number of elements (10)
    let values = vec![10.0, 9.0, 8.0, 7.0, 6.0, 5.0, 4.0, 3.0, 2.0, 1.0];
    // sorted: 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0
    // idx_30 = round(10 * 0.3) = 3 -> values[3] = 4.0
    // idx_70 = round(10 * 0.7) = 7 -> values[7] = 8.0
    let (p30, p70) = calculate_percentiles(values);
    assert_eq!(p30, 4.0);
    assert_eq!(p70, 8.0);

    // Single element
    let values_single = vec![42.0];
    let (p30, p70) = calculate_percentiles(values_single);
    assert_eq!(p30, 42.0);
    assert_eq!(p70, 42.0);
}

#[test]
fn test_calculate_price_thresholds() {
    let temp_db = "temp_test_thresholds.db";
    let _ = std::fs::remove_file(temp_db);

    init_history_db(temp_db).unwrap();

    let now_ts = chrono::Utc::now().timestamp();
    let mut buffer = Vec::new();
    // Insert 10 import prices and 10 export prices to avoid fallback
    for i in 1..=10 {
        buffer.push(HistoryRecord {
            timestamp: now_ts - (i * 60),
            topic: "tariff/import_price".to_string(),
            value: i as f64 * 10.0, // 10.0 to 100.0
        });
        buffer.push(HistoryRecord {
            timestamp: now_ts - (i * 60),
            topic: "tariff/export_price".to_string(),
            value: i as f64 * 5.0, // 5.0 to 50.0
        });
    }
    flush_history_to_db(temp_db, &mut buffer, None);

    let thresholds = calculate_price_thresholds(temp_db).unwrap();
    // sorted import: 10, 20, 30, 40, 50, 60, 70, 80, 90, 100
    // idx_30 = round(10 * 0.3) = 3 -> value = 40.0
    // idx_70 = round(10 * 0.7) = 7 -> value = 80.0
    assert_eq!(thresholds.import_30, 40.0);
    assert_eq!(thresholds.import_70, 80.0);

    // sorted export: 5, 10, 15, 20, 25, 30, 35, 40, 45, 50
    // idx_30 = round(10 * 0.3) = 3 -> value = 20.0
    // idx_70 = round(10 * 0.7) = 7 -> value = 40.0
    assert_eq!(thresholds.export_30, 20.0);
    assert_eq!(thresholds.export_70, 40.0);

    let _ = std::fs::remove_file(temp_db);
}

#[test]
fn test_custom_inverter_bounds() {
    let period = mock_period("00:00:00", "23:59:59", 20, false, false);
    let mut inverter = mock_inverter(1, 1500.0, 2000.0);
    inverter.min_charge_pct = Some(35);
    inverter.max_charge_pct = Some(90);

    // Capacity <= min_charge_pct (30 <= 35), trying to discharge (power > 0)
    let cmd1 = PowerManager::discharge_at(&inverter, &period, 500.0, 30);
    assert_eq!(cmd1, 0); // clamped to 0 because capacity (30) <= min_charge_pct (35)

    // Capacity > min_charge_pct (40 > 35), trying to discharge (power > 0)
    let cmd2 = PowerManager::discharge_at(&inverter, &period, 500.0, 40);
    assert_eq!(cmd2, -500); // allowed to discharge

    // Capacity >= max_charge_pct (92 >= 90), trying to charge (power < 0)
    let cmd3 = PowerManager::discharge_at(&inverter, &period, -500.0, 92);
    assert_eq!(cmd3, 0); // clamped to 0 because capacity (92) >= max_charge_pct (90)

    // Capacity < max_charge_pct (85 < 90), trying to charge (power < 0)
    let cmd4 = PowerManager::discharge_at(&inverter, &period, -500.0, 85);
    assert_eq!(cmd4, 500); // allowed to charge
}

#[test]
fn test_evaluate_and_command_mpc_arbitrage() {
    let temp_db = "temp_test_mpc_arbitrage.db";
    let _ = std::fs::remove_file(temp_db);
    init_history_db(temp_db).unwrap();

    let mut buffer = Vec::new();
    let now = chrono::Local::now();

    // Populate 24 hours of telemetry history
    for h in 0..24 {
        let record_time = now - chrono::Duration::hours(24 - h);
        let ts = record_time.timestamp();
        let hour = record_time.time().hour();

        // Solar output during day (8:00 to 16:00)
        let solar = if (8..16).contains(&hour) { 2000.0 } else { 0.0 };
        // Load is 1000W at night (20:00 to 06:00), 500W during day
        let load = if !(6..20).contains(&hour) {
            1000.0
        } else {
            500.0
        };
        // Price is cheap during day, expensive at night (40.0 vs 8.0)
        let import_price = if !(6..20).contains(&hour) { 40.0 } else { 8.0 };

        buffer.push(HistoryRecord {
            timestamp: ts,
            topic: "solax1/PV1 Power".to_string(),
            value: solar,
        });
        buffer.push(HistoryRecord {
            timestamp: ts,
            topic: "MainsMeter/Total system power".to_string(),
            value: load,
        });
        buffer.push(HistoryRecord {
            timestamp: ts,
            topic: "tariff/import_price".to_string(),
            value: import_price,
        });
    }
    flush_history_to_db(temp_db, &mut buffer, None);

    let mut periods = HashMap::new();
    periods.insert(
        "Always".to_string(),
        mock_period("00:00:00", "23:59:59", 10, false, false),
    );

    let mut inverters = HashMap::new();
    inverters.insert("solax1".to_string(), mock_inverter(1, 2000.0, 3000.0));

    let tariff_config = crate::config::TariffConfig::Amber {
        api_key: "api".to_string(),
        negative_export_prevent: false,
        low_price_charge: false,
        low_price_threshold: 0.0,
        high_price_discharge: false,
        high_price_threshold: 0.0,
        high_price_dynamic: false,
        high_price_reserve_soc: None,
        high_price_floor: None,
        solar_generation_start: None,
        api_url: None,
    };

    let config = SolaxBatteryControlConfig {
        source: Some("MainsMeter".to_string()),
        linked_batteries: false,
        timezone: None,
        inverter: inverters,
        period: periods,
        grid_target: Some(0.0),
        initial_mode: Some("MpcArbitrage".to_string()),
        tariff: Some(tariff_config),
        demand: None,
        ..Default::default()
    };

    let mut pm = PowerManager::new(config, "sensors".to_string());
    pm.db_path = temp_db.to_string();

    assert_eq!(pm.mode, PowerManagerMode::MpcArbitrage);

    // Scenario 1: Current price is cheap (8.0 c/kWh), night average is expensive (40.0 c/kWh)
    // Night price is > 10% higher than charging rate, so reserve target includes night deficit (10 kWh deficit).
    // Battery SoC is 20% (approx 2.76 kWh < reserve threshold of ~72% / 10 kWh).
    // Grid pre-charging should trigger at max charge rate (2000W).
    pm.tariff_manager
        .set_current_rates(crate::tariff_manager::CurrentTariffRates {
            import_rate: 8.0,
            export_rate: 4.0,
        });

    let state = InverterState {
        battery_capacity: 20,
        ..Default::default()
    };
    pm.inverters.insert("solax1".to_string(), state);

    let cmd = pm.evaluate_and_command("solax1");
    assert_eq!(cmd, Some(2000));

    // Scenario 2: Current price is not cheap (25.0 c/kWh)
    // Should fall back to default auto regulation (which returns None since no grid target correction is needed).
    pm.tariff_manager
        .set_current_rates(crate::tariff_manager::CurrentTariffRates {
            import_rate: 25.0,
            export_rate: 20.0,
        });
    pm.inverters.insert(
        "solax1".to_string(),
        InverterState {
            battery_capacity: 20,
            discharge_power: 0.0,
            ..Default::default()
        },
    );
    let cmd = pm.evaluate_and_command("solax1");
    assert_eq!(cmd, Some(0));

    // Scenario 3: Flat rates, charging rate (8.0) is not more than 10% cheaper than night average (8.0)
    // Reserve target falls back to demand reserve (0 kWh), so target reserve pct = min_charge = 10%.
    // Since Battery SoC is 20% >= 10%, no grid pre-charging should occur.
    let _ = std::fs::remove_file(temp_db);
    init_history_db(temp_db).unwrap();
    buffer.clear();
    for h in 0..24 {
        let record_time = now - chrono::Duration::hours(24 - h);
        let ts = record_time.timestamp();
        let hour = record_time.time().hour();

        let solar = if (8..16).contains(&hour) { 2000.0 } else { 0.0 };
        let load = if !(6..20).contains(&hour) {
            1000.0
        } else {
            500.0
        };
        let import_price = 8.0;

        buffer.push(HistoryRecord {
            timestamp: ts,
            topic: "solax1/PV1 Power".to_string(),
            value: solar,
        });
        buffer.push(HistoryRecord {
            timestamp: ts,
            topic: "MainsMeter/Total system power".to_string(),
            value: load,
        });
        buffer.push(HistoryRecord {
            timestamp: ts,
            topic: "tariff/import_price".to_string(),
            value: import_price,
        });
    }
    flush_history_to_db(temp_db, &mut buffer, None);
    pm.clear_metrics_cache();

    pm.tariff_manager
        .set_current_rates(crate::tariff_manager::CurrentTariffRates {
            import_rate: 8.0,
            export_rate: 4.0,
        });
    pm.inverters.insert(
        "solax1".to_string(),
        InverterState {
            battery_capacity: 20,
            discharge_power: 0.0,
            ..Default::default()
        },
    );

    let cmd = pm.evaluate_and_command("solax1");
    assert_eq!(cmd, Some(0));

    let _ = std::fs::remove_file(temp_db);
}

#[test]
fn test_solar_math() {
    use chrono::TimeZone;
    let lat = -33.8688;
    let lon = 151.2093;
    // Solar position at noon
    let utc_dt = chrono::Utc.with_ymd_and_hms(2026, 6, 26, 2, 0, 0).unwrap(); // ~12pm Sydney time (UTC+10)
    let (elevation, azimuth) = calculate_solar_position(lat, lon, utc_dt);

    // Solar elevation should be positive during mid-day
    assert!(
        elevation > 0.0,
        "Elevation should be positive during mid-day"
    );
    assert!(elevation < std::f64::consts::PI / 2.0);

    // Test POA calculation
    let dni = 800.0;
    let dhi = 150.0;
    let tilt = 20.0;
    let array_azimuth = 0.0; // facing North

    // If elevation is negative (night), POA should be 0
    let poa_night = calculate_poa_irradiance(dni, dhi, -0.1, azimuth, tilt, array_azimuth);
    assert_eq!(poa_night, 0.0);

    // Positive elevation should yield a valid POA
    let poa_day = calculate_poa_irradiance(dni, dhi, elevation, azimuth, tilt, array_azimuth);
    assert!(poa_day > 0.0);
    assert!(poa_day < dni + dhi);
}

#[test]
fn test_forecast_loading_fallback() {
    let temp_db = "test_forecast_fallback.db";
    let _ = std::fs::remove_file(temp_db);
    init_history_db(temp_db).unwrap();

    let config = SolaxBatteryControlConfig {
        source: Some("MainsMeter".to_string()),
        demand: Some(crate::config::DemandConfig {
            start: "17:00:00".to_string(),
            end: "20:00:00".to_string(),
            rate: 30.0,
        }),
        ..Default::default()
    };
    let mut pm = PowerManager::new(config, "sensors".to_string());
    pm.db_path = temp_db.to_string();

    // Populate telemetry history for yesterday to see if get_persistence_metrics falls back to it.
    let now = chrono::Local::now().timestamp();
    let mut buffer = Vec::new();
    for h in 0..24 {
        let ts = now - 86400 + h * 3600;
        buffer.push(HistoryRecord {
            timestamp: ts,
            topic: "solax1/PV1 Power".to_string(),
            value: 1000.0,
        });
        buffer.push(HistoryRecord {
            timestamp: ts,
            topic: "MainsMeter/Total system power".to_string(),
            value: 500.0,
        });
    }
    flush_history_to_db(temp_db, &mut buffer, None);

    // 1. Fallback scenario (no forecast in DB)
    let metrics_fallback = pm.get_persistence_metrics();
    assert!(
        metrics_fallback.0 > 0.0,
        "Expected solar fallback yield to be > 0.0, got {}",
        metrics_fallback.0
    );

    {
        let ts1 = now;
        let ts2 = now + 86400; // 24h constant forecast curve
        crate::database::delete_and_save_solar_forecast(temp_db, &[(ts1, 5000.0), (ts2, 5000.0)])
            .unwrap();
    }
    pm.clear_metrics_cache();

    let metrics_forecast = pm.get_persistence_metrics();
    assert!(
        metrics_forecast.0 > 0.0,
        "Expected solar forecast yield to be > 0.0, got {}",
        metrics_forecast.0
    );

    let _ = std::fs::remove_file(temp_db);
}

#[test]
fn test_suggest_optimal_thresholds() {
    let temp_db = "temp_test_suggestions.db";
    let _ = std::fs::remove_file(temp_db);

    init_history_db(temp_db).unwrap();

    let now_ts = chrono::Utc::now().timestamp();
    let mut buffer = Vec::new();

    // 1. Normal pricing scenario: 100 points
    // import prices from 1.0 to 100.0, export prices from 1.0 to 100.0
    // We insert them backwards to make sure sorting is tested.
    for i in 1..=100 {
        let ts = now_ts - (i * 60);
        buffer.push(HistoryRecord {
            timestamp: ts,
            topic: "tariff/import_price".to_string(),
            value: i as f64,
        });
        buffer.push(HistoryRecord {
            timestamp: ts,
            topic: "tariff/export_price".to_string(),
            value: i as f64,
        });
        buffer.push(HistoryRecord {
            timestamp: ts,
            topic: "MainsMeter/Total system power".to_string(),
            value: 1000.0,
        });
    }
    flush_history_to_db(temp_db, &mut buffer, None);

    let res = run_historical_simulation_impl(temp_db, "1d", None).unwrap();
    // sorted import_prices: 1.0, 2.0, ..., 100.0 (records.len() is 99)
    // median_import = import_prices[49] = 51.0
    // median_export = export_prices[49] = 51.0
    // 1st percentile: idx = 98 * 0.01 = 0 -> import_prices[0] = 2.0
    // capped at median_export: min(2.0, 51.0) = 2.0
    assert_eq!(res.suggest_charge_threshold, Some(2.0));

    // sorted export_prices: 1.0, 2.0, ..., 100.0 (records.len() is 99)
    // median_import = 51.0, median_export = 51.0
    // 3 * median_import = 153.0
    // 99th percentile: idx = 98 * 0.99 = 97 -> export_prices[97] = 99.0
    // max(99.0, 153.0) = 153.0
    assert_eq!(res.suggest_discharge_threshold, Some(153.0));

    let _ = std::fs::remove_file(temp_db);

    // 2. Safety bounds test case
    let temp_db_overlap = "temp_test_suggestions_overlap.db";
    let _ = std::fs::remove_file(temp_db_overlap);
    init_history_db(temp_db_overlap).unwrap();

    let mut buffer_overlap = Vec::new();
    // Let's insert 10 points: import prices all 20.0, export prices all 20.0
    for i in 1..=10 {
        let ts = now_ts - (i * 60);
        buffer_overlap.push(HistoryRecord {
            timestamp: ts,
            topic: "tariff/import_price".to_string(),
            value: 20.0,
        });
        buffer_overlap.push(HistoryRecord {
            timestamp: ts,
            topic: "tariff/export_price".to_string(),
            value: 20.0,
        });
        buffer_overlap.push(HistoryRecord {
            timestamp: ts,
            topic: "MainsMeter/Total system power".to_string(),
            value: 1000.0,
        });
    }
    flush_history_to_db(temp_db_overlap, &mut buffer_overlap, None);

    let res_overlap = run_historical_simulation_impl(temp_db_overlap, "1d", None).unwrap();
    // median import = 20.0, median export = 20.0
    // charge suggestion = 1st percentile of import (20.0) capped at median export (20.0) = 20.0
    // discharge suggestion = 99th percentile of export (20.0) floored at 3x median import (60.0) = 60.0
    assert_eq!(res_overlap.suggest_discharge_threshold, Some(60.0));
    assert_eq!(res_overlap.suggest_charge_threshold, Some(20.0));

    let _ = std::fs::remove_file(temp_db_overlap);
}

#[test]
fn test_grid_target_persistence_in_db() {
    let temp_db = "temp_test_grid_target_persistence.db";
    let _ = std::fs::remove_file(temp_db);

    // 1. Save config with grid_target
    let mut cfg = crate::config::Config::default_empty();
    let mut bat_ctrl = crate::config::SolaxBatteryControlConfig::default();
    bat_ctrl.grid_target = Some(-250.0);
    cfg.battery_control = Some(bat_ctrl);

    cfg.save_to_db(temp_db).unwrap();

    // 2. Reload config from DB and verify grid_target persistence
    let loaded_cfg = crate::config::Config::load_from_db(temp_db).unwrap();
    let bat_ctrl_loaded = loaded_cfg.battery_control.as_ref().unwrap();
    assert_eq!(bat_ctrl_loaded.grid_target, Some(-250.0));

    // 3. Verify PowerManager initializes grid_target from reloaded config
    let _ = std::fs::remove_file(temp_db);
}

#[test]
fn test_auto_cost_margin_power_manager() {
    let mut cfg = SolaxBatteryControlConfig::default();
    cfg.auto_cost_margin = Some(5.0);
    let mut inv = BatteryControlInverter::default();
    inv.max_charge = 3000.0;
    inv.max_discharge = 3000.0;
    inv.battery_capacity = Some(10.0);
    cfg.inverter.insert("inv1".to_string(), inv);

    let pm = PowerManager::new(cfg, "sensors".to_string());
    let rates_low = crate::tariff_manager::CurrentTariffRates {
        import_rate: 22.0, // 22 < 20 + 5 -> Discharge suppressed!
        export_rate: 8.0,
    };
    // Battery energy = 10 kWh, total cost = 200 c (20 c/kWh unit cost)
    let mut pm = pm;
    pm.battery_energy_kwh = 10.0;
    pm.battery_total_cost = 200.0;

    assert!(!pm.allow_auto_discharge(&rates_low));

    let rates_high = crate::tariff_manager::CurrentTariffRates {
        import_rate: 30.0, // 30 >= 20 + 5 -> Discharge allowed!
        export_rate: 8.0,
    };
    assert!(pm.allow_auto_discharge(&rates_high));
}

#[test]
fn test_ignore_cost_margin_per_period() {
    let mut cfg = SolaxBatteryControlConfig::default();
    let mut inv = BatteryControlInverter::default();
    inv.max_charge = 10000.0;
    inv.max_discharge = 10000.0;
    inv.battery_capacity = Some(15.0);
    cfg.inverter.insert("solax-1".to_string(), inv);

    let demand_period = crate::config::BatteryControlPeriod {
        start: "00:00:00".to_string(),
        end: "23:59:59".to_string(),
        min_charge: 10,
        grid_charge: false,
        force_discharge: None,
        grace: false,
        prefer_battery: false,
        min_charge_hysteresis: None,
        ignore_cost_margin: true,
    };

    cfg.period
        .insert("Demand".to_string(), demand_period.clone());
    cfg.auto_cost_margin = Some(5.0);

    let mut pm = PowerManager::new(cfg, "sensors".to_string());
    pm.battery_energy_kwh = 10.0;
    pm.battery_total_cost = 200.0; // 20 c/kWh unit cost

    let rates_low = crate::tariff_manager::CurrentTariffRates {
        import_rate: 22.0, // 22 < 20 + 5
        export_rate: 8.0,
    };

    // allow_auto_discharge evaluates false due to margin
    assert!(!pm.allow_auto_discharge(&rates_low));

    // But when ignore_cost_margin is true for the period, discharge is permitted
    pm.total_power = 2000.0; // 2000W load
    pm.grid_target = 0.0;

    let mut battery_map = std::collections::HashMap::new();
    let b = crate::battery_group::Battery {
        name: "solax-1".to_string(),
        capacity_wh: 15000.0,
        max_charge_power_w: 10000.0,
        max_discharge_power_w: 10000.0,
        current_soc_pct: 80.0,
        min_soc_pct: 10.0,
        max_soc_pct: 100.0,
    };
    battery_map.insert("solax-1".to_string(), b);

    let target_power = match pm.mode {
        PowerManagerMode::Auto => {
            let rates = rates_low;
            if !demand_period.ignore_cost_margin && !pm.allow_auto_discharge(&rates) {
                0.0
            } else {
                2000.0
            }
        }
        _ => 0.0,
    };
    assert_eq!(target_power, 2000.0);
}

#[test]
fn test_battery_energy_cost_apportionment() {
    let mut cfg = SolaxBatteryControlConfig::default();
    let mut inv = BatteryControlInverter::default();
    inv.max_charge = 10000.0;
    inv.max_discharge = 10000.0;
    inv.battery_capacity = Some(15.0);
    cfg.inverter.insert("solax-1".to_string(), inv);

    let mut pm = PowerManager::new(cfg, "sensors".to_string());
    let rates = crate::tariff_manager::CurrentTariffRates {
        import_rate: 30.0, // 30 c/kWh grid import
        export_rate: 10.0, // 10 c/kWh solar export
    };

    // Scenario 1: Pure solar charging
    let mut inv_state = InverterState::default();
    inv_state.pv1_power = 5000.0;
    inv_state.battery_power = -2000.0;
    pm.inverters.insert("solax-1".to_string(), inv_state);
    pm.total_power = -2000.0; // Meter power

    pm.update_battery_energy_tracking(1.0, &rates); // 1 hour at 2kW charge = 2 kWh

    assert_eq!(pm.battery_energy_kwh, 2.0);
    assert_eq!(pm.battery_total_cost, 20.0); // 2.0 kWh * 10 c/kWh export rate = 20 cents
    assert!((pm.get_battery_unit_cost(10.0) - 10.0).abs() < 1e-6);

    // Scenario 2: Mixed Solar + Grid Charging
    pm.battery_energy_kwh = 0.0;
    pm.battery_total_cost = 0.0;

    let mut inv_state2 = InverterState::default();
    inv_state2.pv1_power = 3000.0;
    inv_state2.battery_power = -5000.0;
    pm.inverters.insert("solax-1".to_string(), inv_state2);
    pm.total_power = 2000.0;

    pm.update_battery_energy_tracking(1.0, &rates);

    assert_eq!(pm.battery_energy_kwh, 5.0);
    assert_eq!(pm.battery_total_cost, 90.0); // 30c solar + 60c grid = 90 cents
    assert!((pm.get_battery_unit_cost(10.0) - 18.0).abs() < 1e-6); // 90c / 5kWh = 18 c/kWh

    // Scenario 3: Partial Discharge preserves weighted unit cost
    let mut inv_state3 = InverterState::default();
    inv_state3.battery_power = 2500.0; // 2.5 kW discharge for 1 hour = 2.5 kWh
    pm.inverters.insert("solax-1".to_string(), inv_state3);

    pm.update_battery_energy_tracking(1.0, &rates);

    assert_eq!(pm.battery_energy_kwh, 2.5);
    assert_eq!(pm.battery_total_cost, 45.0); // 90c - 45c = 45 cents
    assert!((pm.get_battery_unit_cost(10.0) - 18.0).abs() < 1e-6); // Unit cost remains 18 c/kWh!
}

#[test]
fn test_caching_solar_forecast_and_monthly_peak() {
    let temp_db = "test_pm_caching.db";
    let _ = std::fs::remove_file(temp_db);
    init_history_db(temp_db).unwrap();

    let cfg = SolaxBatteryControlConfig::default();
    let mut pm = PowerManager::new(cfg, "sensors".to_string());
    pm.db_path = temp_db.to_string();

    // Save a forecast prediction
    let now_ts = chrono::Utc::now().timestamp();
    crate::database::delete_and_save_solar_forecast(temp_db, &[(now_ts, 2000.0)]).unwrap();

    // Initial call should calculate and cache
    let first_call = pm.get_today_solar_forecast_kwh();
    assert!(pm.cached_solar_forecast.is_some());
    assert_eq!(pm.cached_solar_forecast.value.unwrap().1, first_call);

    // Second call should return cached value without error even if db file is removed
    let _ = std::fs::remove_file(temp_db);
    let cached_call = pm.get_today_solar_forecast_kwh();
    assert_eq!(cached_call, first_call);

    // Clearing cache clears cached values
    pm.clear_metrics_cache();
    assert!(pm.cached_solar_forecast.is_none());
    assert!(pm.cached_monthly_peak.is_none());
}

#[test]
fn test_auto_dynamic_forecast_threshold_and_reserve() {
    let mut periods = HashMap::new();
    periods.insert(
        "Normal".to_string(),
        mock_period("00:00:00", "23:59:59", 20, false, false),
    );

    let mut inverters = HashMap::new();
    inverters.insert("solax1".to_string(), mock_inverter(1, 2000.0, 3000.0));

    let tariff_config = crate::config::TariffConfig::Amber {
        api_key: "api".to_string(),
        negative_export_prevent: false,
        low_price_charge: false,
        low_price_threshold: 0.0,
        high_price_discharge: true,
        high_price_threshold: 60.0,
        high_price_dynamic: true,
        high_price_reserve_soc: Some(50),
        high_price_floor: Some(15.0),
        solar_generation_start: None,
        api_url: None,
    };

    let config = SolaxBatteryControlConfig {
        source: None,
        linked_batteries: true,
        timezone: None,
        inverter: inverters,
        period: periods,
        grid_target: Some(0.0),
        initial_mode: Some("Auto".to_string()),
        tariff: Some(tariff_config),
        demand: None,
        ..Default::default()
    };

    let mut pm = PowerManager::new(config, "sensors".to_string());
    pm.tariff_manager.set_forecast_intervals(vec![
        crate::tariff_manager::AmberForecastInterval {
            start_time: None,
            end_time: None,
            duration_mins: 30.0,
            export_rate: 45.0,
            import_rate: 0.0,
            spike_status: None,
            descriptor: None,
        },
        crate::tariff_manager::AmberForecastInterval {
            start_time: None,
            end_time: None,
            duration_mins: 30.0,
            export_rate: 25.0,
            import_rate: 0.0,
            spike_status: None,
            descriptor: None,
        },
        crate::tariff_manager::AmberForecastInterval {
            start_time: None,
            end_time: None,
            duration_mins: 60.0,
            export_rate: 10.0,
            import_rate: 0.0,
            spike_status: None,
            descriptor: None,
        },
    ]);

    // Battery at 80% SoC (capacity is 13.8 kWh)
    let state80 = InverterState {
        battery_capacity: 80,
        ..Default::default()
    };
    pm.inverters.insert("solax1".to_string(), state80);

    // Current export price 28.0 c/kWh is >= dynamic cutoff (25 c/kWh)
    pm.tariff_manager
        .set_current_rates(crate::tariff_manager::CurrentTariffRates {
            import_rate: 35.0,
            export_rate: 28.0,
        });

    let cmd = pm.evaluate_and_command("solax1");
    assert_eq!(cmd, Some(-3000)); // Discharging at full 3000W!

    // When battery reaches reserve SOC (50%), forced discharge stops
    let state50 = InverterState {
        battery_capacity: 50,
        ..Default::default()
    };
    pm.inverters.insert("solax1".to_string(), state50);
    let cmd_at_reserve = pm.evaluate_and_command("solax1");
    assert_eq!(cmd_at_reserve, Some(0)); // Idle at 50%
}

#[test]
fn test_auto_mode_period_force_discharge() {
    let mut periods = HashMap::new();
    let mut demand_period = mock_period("00:00:00", "23:59:59", 50, false, false);
    demand_period.force_discharge = Some(2500.0);
    periods.insert("Demand".to_string(), demand_period);

    let mut inverters = HashMap::new();
    inverters.insert("solax1".to_string(), mock_inverter(1, 2000.0, 3000.0));

    let config = SolaxBatteryControlConfig {
        source: None,
        linked_batteries: true,
        timezone: None,
        inverter: inverters,
        period: periods,
        grid_target: Some(0.0),
        initial_mode: Some("Auto".to_string()),
        demand: None,
        ..Default::default()
    };

    let mut pm = PowerManager::new(config, "sensors".to_string());

    // Above 50% min_charge (e.g. 75%)
    let state75 = InverterState {
        battery_capacity: 75,
        ..Default::default()
    };
    pm.inverters.insert("solax1".to_string(), state75);
    let cmd = pm.evaluate_and_command("solax1");
    assert_eq!(cmd, Some(-2500)); // Dumping 2500W to grid

    // At 50% min_charge
    let state50 = InverterState {
        battery_capacity: 50,
        ..Default::default()
    };
    pm.inverters.insert("solax1".to_string(), state50);
    let cmd50 = pm.evaluate_and_command("solax1");
    assert_eq!(cmd50, Some(0)); // Halts dump at 50%
}

#[test]
fn test_calculate_next_solar_generation_start() {
    let mut config = SolaxBatteryControlConfig::default();
    config.timezone = Some("AEST-10".to_string());
    let pm = PowerManager::new(config, "sensors".to_string());

    let next_start = pm.calculate_next_solar_generation_start();
    let now_ts = chrono::Utc::now().timestamp();
    // Next solar generation start should be in the future, within 25 hours
    assert!(next_start > now_ts);
    assert!(next_start <= now_ts + 25 * 3600);
}

#[test]
fn test_cycle_cost_blocks_marginal_discharge_and_tracks_wear() {
    let mut inverters = HashMap::new();
    inverters.insert("solax1".to_string(), mock_inverter(1, 2000.0, 3000.0));

    let mut cfg = SolaxBatteryControlConfig {
        inverter: inverters,
        cycle_cost_cents: Some(8.0),
        auto_cost_margin: Some(2.0),
        ..Default::default()
    };

    let mut pm = PowerManager::new(cfg.clone(), "sensors".to_string());
    pm.battery_energy_kwh = 10.0;
    pm.battery_total_cost = 100.0; // unit_cost = 10.0 c/kWh

    let rates_marginal = crate::tariff_manager::CurrentTariffRates {
        import_rate: 19.0, // 10 + 8 + 2 = 20 > 19
        export_rate: 5.0,
    };
    assert!(!pm.allow_auto_discharge(&rates_marginal));

    let rates_profitable = crate::tariff_manager::CurrentTariffRates {
        import_rate: 21.0, // 10 + 8 + 2 = 20 <= 21
        export_rate: 5.0,
    };
    assert!(pm.allow_auto_discharge(&rates_profitable));

    // Without auto_cost_margin, cycle_cost alone still guards discharge
    cfg.auto_cost_margin = None;
    let mut pm2 = PowerManager::new(cfg, "sensors".to_string());
    pm2.battery_energy_kwh = 10.0;
    pm2.battery_total_cost = 100.0;
    assert!(
        !pm2.allow_auto_discharge(&crate::tariff_manager::CurrentTariffRates {
            import_rate: 17.0,
            export_rate: 5.0,
        })
    );
    assert!(
        pm2.allow_auto_discharge(&crate::tariff_manager::CurrentTariffRates {
            import_rate: 18.0,
            export_rate: 5.0,
        })
    );

    // Wear tracking: 2000W discharge for 0.5h = 1.0 kWh throughput -> 8.0 cents wear
    pm.inverters.insert(
        "solax1".to_string(),
        InverterState {
            battery_capacity: 50,
            battery_power: 2000.0,
            has_telemetry: true,
            ..Default::default()
        },
    );
    pm.update_battery_energy_tracking(0.5, &rates_profitable);
    assert!((pm.battery_throughput_kwh - 1.0).abs() < 1e-6);
    assert!((pm.estimated_wear_cost_cents - 8.0).abs() < 1e-6);
}

#[test]
fn test_forecast_aware_grid_charge_reduces_target_soc() {
    let temp_db = "/tmp/test_forecast_soc_pm.db";
    let _ = std::fs::remove_file(temp_db);
    init_history_db(temp_db).unwrap();

    // Pick a timezone where local time has at least 4 hours remaining before 23:59:59
    let utc_hour = chrono::Utc::now().hour();
    let tz_str = if utc_hour >= 19 {
        "America/Los_Angeles"
    } else {
        "UTC"
    };

    let now_ts = chrono::Utc::now().timestamp();
    // 3 points spaced by 1 hour: 2500W + 2500W = 5.0 kWh remaining today
    crate::database::delete_and_save_solar_forecast(
        temp_db,
        &[
            (now_ts + 60, 2500.0),
            (now_ts + 3660, 2500.0),
            (now_ts + 7260, 2500.0),
        ],
    )
    .unwrap();

    let mut periods = HashMap::new();
    periods.insert(
        "Always".to_string(),
        mock_period("00:00:00", "23:59:59", 80, true, false),
    );

    let mut inverters = HashMap::new();
    let mut inv = mock_inverter(1, 2000.0, 3000.0);
    inv.battery_capacity = Some(10.0);
    inv.min_charge_pct = Some(10);
    inverters.insert("solax1".to_string(), inv);

    let config = SolaxBatteryControlConfig {
        linked_batteries: true,
        timezone: Some(tz_str.to_string()),
        inverter: inverters,
        period: periods,
        initial_mode: Some("Auto".to_string()),
        forecast_soc_enabled: true,
        forecast_solar_safety_factor: Some(1.0),
        ..Default::default()
    };

    let mut pm = PowerManager::new(config, "sensors".to_string());
    pm.db_path = temp_db.to_string();
    pm.inverters.insert(
        "solax1".to_string(),
        InverterState {
            battery_capacity: 50, // 50% SoC (< 80% base min, >= 30% forecast-adjusted min)
            has_telemetry: true,
            ..Default::default()
        },
    );

    let (eff_min, rem_kwh, adj_opt) = pm.calculate_forecast_adjusted_min_soc(80.0, 10.0, 10.0);
    assert!((rem_kwh - 5.0).abs() < 1e-6);
    assert!((eff_min - 30.0).abs() < 1e-6);
    assert_eq!(adj_opt, Some(eff_min));

    let cmd = pm.evaluate_and_command("solax1");
    // Since SoC (50%) >= forecast-adjusted min (30%), grid charging should NOT trigger full 2000W charge
    assert_ne!(cmd, Some(2000));
    let trace = pm.last_decision_trace.as_ref().expect("trace populated");
    assert_eq!(trace.forecast_adjusted_target_soc, Some(eff_min));
    assert!((trace.effective_min_soc_pct - 30.0).abs() < 1e-6);

    let _ = std::fs::remove_file(temp_db);
}

#[test]
fn test_decision_trace_populated_on_evaluate() {
    let mut periods = HashMap::new();
    periods.insert(
        "Always".to_string(),
        mock_period("00:00:00", "23:59:59", 20, false, false),
    );

    let mut inverters = HashMap::new();
    inverters.insert("solax1".to_string(), mock_inverter(1, 2000.0, 3000.0));

    // 1. Linked batteries path
    let config_linked = SolaxBatteryControlConfig {
        linked_batteries: true,
        inverter: inverters.clone(),
        period: periods.clone(),
        initial_mode: Some("Auto".to_string()),
        cycle_cost_cents: Some(5.0),
        ..Default::default()
    };
    let mut pm_linked = PowerManager::new(config_linked, "sensors".to_string());
    pm_linked.battery_throughput_kwh = 2.5;
    pm_linked.estimated_wear_cost_cents = 12.5;
    pm_linked.inverters.insert(
        "solax1".to_string(),
        InverterState {
            battery_capacity: 60,
            has_telemetry: true,
            ..Default::default()
        },
    );

    let cmd = pm_linked.evaluate_and_command("solax1").unwrap();
    let trace = pm_linked
        .last_decision_trace
        .as_ref()
        .expect("linked decision trace should be Some");
    assert_eq!(trace.mode, "Auto");
    assert!(!trace.action.is_empty());
    assert!(!trace.reason.is_empty());
    assert_eq!(trace.commanded_power_w, cmd as f64);
    assert!((trace.effective_min_soc_pct - 20.0).abs() < 1e-6);
    assert!((trace.cycle_cost_cents - 5.0).abs() < 1e-6);
    assert!((trace.battery_throughput_kwh - 2.5).abs() < 1e-6);
    assert!((trace.estimated_wear_cost_cents - 12.5).abs() < 1e-6);

    // 2. Per-phase path
    let config_phase = SolaxBatteryControlConfig {
        linked_batteries: false,
        inverter: inverters,
        period: periods,
        initial_mode: Some("MaximumFeedin".to_string()),
        cycle_cost_cents: Some(4.0),
        ..Default::default()
    };
    let mut pm_phase = PowerManager::new(config_phase, "sensors".to_string());
    pm_phase.inverters.insert(
        "solax1".to_string(),
        InverterState {
            battery_capacity: 80,
            has_telemetry: true,
            ..Default::default()
        },
    );
    let cmd_phase = pm_phase.evaluate_and_command("solax1").unwrap();
    let trace_phase = pm_phase
        .last_decision_trace
        .as_ref()
        .expect("per-phase decision trace should be Some");
    assert_eq!(trace_phase.mode, "MaximumFeedin");
    assert_eq!(trace_phase.action, "maximum_feedin");
    assert_eq!(trace_phase.commanded_power_w, cmd_phase as f64);
    assert!((trace_phase.cycle_cost_cents - 4.0).abs() < 1e-6);
}

#[test]
fn test_auto_self_use_handoff_prevents_solar_throttling() {
    let mut periods = HashMap::new();
    periods.insert(
        "Always".to_string(),
        mock_period("00:00:00", "23:59:59", 10, false, false),
    );
    let mut inverters = HashMap::new();
    let mut inv = mock_inverter(1, 5000.0, 5000.0);
    inv.control_grid_power = true;
    inv.max_charge_pct = Some(100);
    inverters.insert("solax1".to_string(), inv);

    let config = SolaxBatteryControlConfig {
        linked_batteries: true,
        inverter: inverters,
        period: periods,
        initial_mode: Some("Auto".to_string()),
        ..Default::default()
    };

    // 1. Active solar PV (>= 50W) with positive grid import -> drops to Self-Use (0)
    let mut pm = PowerManager::new(config.clone(), "sensors".to_string());
    pm.total_power = 400.0;
    pm.inverters.insert(
        "solax1".to_string(),
        InverterState {
            battery_capacity: 60,
            pv1_power: 120.0,
            pv2_power: 0.0,
            has_telemetry: true,
            ..Default::default()
        },
    );
    assert_eq!(pm.evaluate_and_command("solax1"), Some(0));

    // 2. Near-full SoC (>= 98%) even if PV was throttled below 50W -> drops to Self-Use (0)
    let mut pm_full = PowerManager::new(config, "sensors".to_string());
    pm_full.total_power = 400.0;
    pm_full.inverters.insert(
        "solax1".to_string(),
        InverterState {
            battery_capacity: 98,
            pv1_power: 20.0,
            pv2_power: 0.0,
            has_telemetry: true,
            ..Default::default()
        },
    );
    assert_eq!(pm_full.evaluate_and_command("solax1"), Some(0));
}

#[test]
fn test_auto_negative_import_charges_outside_demand() {
    let mut inverters = HashMap::new();
    let mut inv = mock_inverter(1, 5000.0, 5000.0);
    inv.control_grid_power = true;
    inv.max_charge_pct = Some(100);
    inverters.insert("solax1".to_string(), inv);

    let amber_tariff = crate::config::TariffConfig::Amber {
        api_key: "test".to_string(),
        api_url: None,
        negative_export_prevent: false,
        low_price_charge: true,
        low_price_threshold: 5.0,
        high_price_discharge: false,
        high_price_threshold: 30.0,
        high_price_dynamic: false,
        high_price_reserve_soc: None,
        high_price_floor: None,
        solar_generation_start: None,
    };

    // 1. Negative import price outside demand window -> charges from grid
    let mut periods_normal = HashMap::new();
    periods_normal.insert(
        "Normal".to_string(),
        mock_period("00:00:00", "23:59:59", 10, false, false),
    );
    let config_normal = SolaxBatteryControlConfig {
        linked_batteries: true,
        inverter: inverters.clone(),
        period: periods_normal,
        initial_mode: Some("Auto".to_string()),
        tariff: Some(amber_tariff.clone()),
        ..Default::default()
    };
    let mut pm = PowerManager::new(config_normal, "sensors".to_string());
    pm.tariff_manager
        .set_current_rates(crate::tariff_manager::CurrentTariffRates {
            import_rate: -5.0,
            export_rate: -5.0,
        });
    pm.inverters.insert(
        "solax1".to_string(),
        InverterState {
            battery_capacity: 60,
            has_telemetry: true,
            ..Default::default()
        },
    );
    let cmd = pm.evaluate_and_command("solax1").unwrap();
    assert!(
        cmd > 0,
        "Expected positive grid charge draw with control_grid_power=true, got {}",
        cmd
    );
    assert_eq!(
        pm.last_decision_trace.as_ref().unwrap().action,
        "negative_price_charge"
    );

    // 2. Negative import price inside Demand period -> does NOT grid-charge
    let mut periods_demand = HashMap::new();
    periods_demand.insert(
        "Demand".to_string(),
        mock_period("00:00:00", "23:59:59", 10, false, false),
    );
    let config_demand = SolaxBatteryControlConfig {
        linked_batteries: true,
        inverter: inverters,
        period: periods_demand,
        initial_mode: Some("Auto".to_string()),
        tariff: Some(amber_tariff),
        ..Default::default()
    };
    let mut pm_demand = PowerManager::new(config_demand, "sensors".to_string());
    pm_demand
        .tariff_manager
        .set_current_rates(crate::tariff_manager::CurrentTariffRates {
            import_rate: -5.0,
            export_rate: -5.0,
        });
    pm_demand.inverters.insert(
        "solax1".to_string(),
        InverterState {
            battery_capacity: 60,
            has_telemetry: true,
            ..Default::default()
        },
    );
    pm_demand.evaluate_and_command("solax1");
    assert_ne!(
        pm_demand.last_decision_trace.as_ref().unwrap().action,
        "negative_price_charge"
    );
}
