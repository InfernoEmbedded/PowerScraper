//! Historical scenario simulation runner and response types.

use super::{calculate_inferred_battery_capacity, get_timezone_offset, parse_time};
use crate::config::SolaxBatteryControlConfig;
use chrono::{NaiveTime, TimeZone};

#[derive(serde::Serialize, Clone, Default, Debug)]
pub struct DailyScenarioResult {
    pub import_kwh: f64,
    pub export_kwh: f64,
    pub cycles: f64,
    pub energy_cost: f64,
}

#[derive(serde::Serialize, Clone, Default, Debug)]
pub struct SimulationResultModel {
    pub import_kwh: f64,
    pub export_kwh: f64,
    pub cycles: f64,
    pub energy_cost: f64,
    pub demand_charges: f64,
    pub net_bill: f64,
    pub daily: std::collections::BTreeMap<String, DailyScenarioResult>,
    pub soc_history: Vec<f32>,
    pub grid_history: Vec<f32>,
}

#[derive(serde::Serialize, Clone, Debug)]
pub struct SimulationResponse {
    pub start_date: String,
    pub end_date: String,
    pub records_simulated: usize,
    pub total_solar_kwh: f64,
    pub total_usage_kwh: f64,
    pub no_battery: SimulationResultModel,
    pub baseline: SimulationResultModel,
    pub auto: SimulationResultModel,
    pub smart_heuristic: SimulationResultModel,
    pub lookahead_mpc: SimulationResultModel,
    pub adaptive_peak: SimulationResultModel,
    pub mpc_arbitrage: SimulationResultModel,
    pub evolved_heuristic: SimulationResultModel,
    pub suggest_charge_threshold: Option<f64>,
    pub suggest_discharge_threshold: Option<f64>,
    pub daily_solar: std::collections::BTreeMap<String, f64>,
    pub daily_usage: std::collections::BTreeMap<String, f64>,
    pub timestamps: Vec<i64>,
    pub solar_history: Vec<f32>,
    pub load_history: Vec<f32>,
    pub dates: Vec<String>,
    pub time_labels: Vec<String>,
}

pub fn run_historical_simulation(db_path: &str, range: &str) -> Result<SimulationResponse, String> {
    run_historical_simulation_impl(db_path, range, None)
}

pub fn load_sim_records(
    db_path: &str,
    range: &str,
) -> Result<
    (
        Vec<crate::simulation::SimRecord>,
        crate::simulation::SimConfig,
    ),
    String,
> {
    let config = crate::config::Config::load_from_db(db_path)
        .unwrap_or_else(|_| crate::config::Config::default_empty());
    let evolved_heuristic_config = config
        .battery_control
        .as_ref()
        .and_then(|bc| bc.evolved_heuristic.clone())
        .unwrap_or_else(|| crate::config::EvolvedHeuristicConfig::default());
    let demand_window = get_demand_window(config.battery_control.as_ref());
    let demand_rate = config
        .battery_control
        .as_ref()
        .and_then(|bc| bc.demand.as_ref())
        .map(|d| d.rate)
        .unwrap_or(0.0);
    let mains_source = config
        .battery_control
        .as_ref()
        .and_then(|bc| bc.source.as_deref())
        .unwrap_or("MainsMeter");

    let (
        negative_export_prevent,
        low_price_charge,
        low_price_threshold,
        high_price_discharge,
        high_price_threshold,
    ) = if let Some(ref bc) = config.battery_control {
        if let Some(crate::config::TariffConfig::Amber {
            negative_export_prevent,
            low_price_charge,
            low_price_threshold,
            high_price_discharge,
            high_price_threshold,
            ..
        }) = bc.tariff.as_ref()
        {
            (
                *negative_export_prevent,
                *low_price_charge,
                *low_price_threshold,
                *high_price_discharge,
                *high_price_threshold,
            )
        } else {
            (true, true, 15.0, true, 30.0) // default simulation settings for non-Amber configurations
        }
    } else {
        (true, true, 15.0, true, 30.0)
    };

    let mut battery_capacity_kwh = 0.0;
    let mut max_power_w = 0.0;
    let mut min_charge_pct = 20;
    let mut max_charge_pct = 100;

    if let Some(ref bc) = config.battery_control {
        std::thread::scope(|s| {
            let mut threads = Vec::new();
            for (inv_name, inv_cfg) in &bc.inverter {
                if !inv_cfg.has_battery() {
                    continue;
                }
                if let Some(cap) = inv_cfg.battery_capacity {
                    battery_capacity_kwh += cap;
                    max_power_w += inv_cfg.max_discharge.max(inv_cfg.max_charge);
                    if let Some(min_pct) = inv_cfg.min_charge_pct {
                        min_charge_pct = min_pct;
                    }
                    if let Some(max_pct) = inv_cfg.max_charge_pct {
                        max_charge_pct = max_pct;
                    }
                } else {
                    let inv_name_clone = inv_name.clone();
                    let inv_cfg_clone = inv_cfg.clone();
                    let handle = s.spawn(move || {
                        let cap = calculate_inferred_battery_capacity(db_path, &inv_name_clone)
                            .unwrap_or(13.8);
                        (cap, inv_cfg_clone)
                    });
                    threads.push(handle);
                }
            }

            for handle in threads {
                if let Ok((cap, inv_cfg)) = handle.join() {
                    battery_capacity_kwh += cap;
                    max_power_w += inv_cfg.max_discharge.max(inv_cfg.max_charge);
                    if let Some(min_pct) = inv_cfg.min_charge_pct {
                        min_charge_pct = min_pct;
                    }
                    if let Some(max_pct) = inv_cfg.max_charge_pct {
                        max_charge_pct = max_pct;
                    }
                }
            }
        });
    }

    if battery_capacity_kwh == 0.0 {
        battery_capacity_kwh = 13.8;
    }
    if max_power_w == 0.0 {
        max_power_w = 5000.0;
    }

    let now_ts = chrono::Local::now().timestamp();
    let start_ts = match range {
        "1d" => now_ts - 86400,
        "1w" => now_ts - 7 * 86400,
        "1m" => now_ts - 30 * 86400,
        "1y" => now_ts - 365 * 86400,
        _ => 0,
    };

    let rows =
        crate::database::get_all_telemetry_since(db_path, start_ts).map_err(|e| e.to_string())?;

    use std::collections::BTreeMap;
    use std::collections::HashMap;

    let mut groups: BTreeMap<i64, HashMap<String, f64>> = BTreeMap::new();
    for (ts, topic, val) in rows {
        let ts_rounded = (ts / 60) * 60;
        let entry = groups.entry(ts_rounded).or_default();
        entry.insert(topic, val);
    }

    let keys: Vec<i64> = groups.keys().cloned().collect();
    if keys.len() < 2 {
        return Err(
            "Insufficient historical telemetry data in database to run simulation.".to_string(),
        );
    }

    let tz_offset = get_timezone_offset(
        config
            .battery_control
            .as_ref()
            .and_then(|bc| bc.timezone.as_deref()),
    );

    let mut records = Vec::new();
    for i in 0..keys.len() - 1 {
        let ts = keys[i];
        let next_ts = keys[i + 1];
        let duration_hours = (next_ts - ts) as f64 / 3600.0;
        if duration_hours > 2.0 {
            continue;
        }

        let g = &groups[&ts];

        let mut solar = 0.0;
        let mut battery = 0.0;
        let mut load = None;
        let mut import_price = None;
        let mut export_price = None;

        for (topic, val) in g {
            if topic.ends_with("/PV1 Power")
                || topic.ends_with("/PV2 Power")
                || topic.contains("/Input 1 Power")
                || topic.contains("/Input 2 Power")
            {
                solar += val;
            } else if topic == &format!("{}/Total system power", mains_source) {
                load = Some(*val);
            } else if topic.ends_with("/Battery Power") {
                battery += val;
            } else if topic == "tariff/import_price" {
                import_price = Some(*val);
            } else if topic == "tariff/export_price" {
                export_price = Some(*val);
            }
        }

        if load.is_none() {
            continue;
        }

        let dt_local = chrono::Utc
            .timestamp_opt(ts, 0)
            .single()
            .map(|utc| utc.with_timezone(&tz_offset))
            .unwrap_or_else(|| chrono::Utc::now().with_timezone(&tz_offset));

        let grid_w = load.unwrap();
        let gross_load_w = (grid_w + solar + battery).max(0.0);

        records.push(crate::simulation::SimRecord {
            timestamp: ts,
            dt_local,
            solar_power_w: solar,
            load_power_w: gross_load_w,
            import_price_cents: import_price.unwrap_or(f64::NAN),
            export_price_cents: export_price.unwrap_or(f64::NAN),
            duration_hours,
            day_solar_kwh: 0.0,
        });
    }

    if records.is_empty() {
        return Err("No aligned telemetry records found for simulation in range.".to_string());
    }

    // Precompute total daily solar generation (kWh)
    let mut daily_solar_kwh_map: std::collections::HashMap<String, f64> =
        std::collections::HashMap::new();
    for r in &records {
        let date_str = r.dt_local.format("%Y-%m-%d").to_string();
        let kwh = (r.solar_power_w / 1000.0) * r.duration_hours;
        *daily_solar_kwh_map.entry(date_str).or_insert(0.0) += kwh;
    }

    for r in &mut records {
        let date_str = r.dt_local.format("%Y-%m-%d").to_string();
        r.day_solar_kwh = *daily_solar_kwh_map.get(&date_str).unwrap_or(&0.0);
    }

    let mut last_imp = 25.0;
    let mut last_exp = 8.0;

    for r in &mut records {
        if !r.import_price_cents.is_nan() {
            last_imp = r.import_price_cents;
        }
        r.import_price_cents = last_imp;

        if !r.export_price_cents.is_nan() {
            last_exp = r.export_price_cents;
        }
        r.export_price_cents = last_exp;
    }

    let periods_list = if let Some(ref bc) = config.battery_control {
        bc.period.values().cloned().collect()
    } else {
        Vec::new()
    };

    let sim_config = crate::simulation::SimConfig {
        battery_capacity_kwh,
        max_power_w,
        min_charge_pct,
        max_charge_pct,
        demand_window,
        demand_rate,
        negative_export_prevent,
        low_price_charge,
        low_price_threshold,
        high_price_discharge,
        high_price_threshold,
        periods: periods_list,
        evolved_heuristic: evolved_heuristic_config,
        evolved_heuristic_monthly: config
            .battery_control
            .as_ref()
            .and_then(|bc| bc.evolved_heuristic_monthly.clone()),
        min_charge_hysteresis: config
            .battery_control
            .as_ref()
            .and_then(|bc| bc.min_charge_hysteresis),
        auto_cost_margin: config
            .battery_control
            .as_ref()
            .and_then(|bc| bc.auto_cost_margin),
    };

    Ok((records, sim_config))
}

pub fn run_historical_simulation_impl(
    db_path: &str,
    range: &str,
    progress_cb: Option<&(dyn Fn(f64, f64) + Send + Sync)>,
) -> Result<SimulationResponse, String> {
    let (records, sim_config) = load_sim_records(db_path, range)?;

    let start_date = records
        .first()
        .unwrap()
        .dt_local
        .format("%Y-%m-%d %H:%M:%S")
        .to_string();
    let end_date = records
        .last()
        .unwrap()
        .dt_local
        .format("%Y-%m-%d %H:%M:%S")
        .to_string();
    let records_simulated = records.len();

    let sim_config_ref = &sim_config;
    let records_ref = &records;

    let threads_res = std::thread::scope(|s| {
        let t_no_bat =
            s.spawn(move || crate::simulation::no_battery::run(records_ref, sim_config_ref));

        let t_base = s.spawn(move || crate::simulation::baseline::run(records_ref, sim_config_ref));

        let t_auto = s.spawn(move || crate::simulation::auto::run(records_ref, sim_config_ref));

        let t_smart =
            s.spawn(move || crate::simulation::smart_heuristic::run(records_ref, sim_config_ref));

        let t_mpc = s.spawn(move || {
            crate::simulation::lookahead_mpc::run(records_ref, sim_config_ref, progress_cb)
        });

        let t_adapt =
            s.spawn(move || crate::simulation::adaptive_peak::run(records_ref, sim_config_ref));

        let t_arb =
            s.spawn(move || crate::simulation::mpc_arbitrage::run(records_ref, sim_config_ref));

        let t_evolved =
            s.spawn(move || crate::simulation::evolved_heuristic::run(records_ref, sim_config_ref));

        (
            t_no_bat.join().unwrap(),
            t_base.join().unwrap(),
            t_auto.join().unwrap(),
            t_smart.join().unwrap(),
            t_mpc.join().unwrap(),
            t_adapt.join().unwrap(),
            t_arb.join().unwrap(),
            t_evolved.join().unwrap(),
        )
    });

    let mut daily_solar = std::collections::BTreeMap::new();
    let mut daily_usage = std::collections::BTreeMap::new();
    let mut total_solar_kwh = 0.0;
    let mut total_usage_kwh = 0.0;
    for r in &records {
        let sol = (r.solar_power_w / 1000.0) * r.duration_hours;
        let usg = (r.load_power_w / 1000.0) * r.duration_hours;
        total_solar_kwh += sol;
        total_usage_kwh += usg;

        let date_str = r.dt_local.date_naive().to_string();
        *daily_solar.entry(date_str.clone()).or_insert(0.0) += sol;
        *daily_usage.entry(date_str).or_insert(0.0) += usg;
    }

    let mut import_prices: Vec<f64> = records.iter().map(|r| r.import_price_cents).collect();
    let mut export_prices: Vec<f64> = records.iter().map(|r| r.export_price_cents).collect();

    import_prices.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    export_prices.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));

    let (suggest_charge_threshold, suggest_discharge_threshold) =
        if !import_prices.is_empty() && !export_prices.is_empty() {
            let median_import = import_prices[import_prices.len() / 2];
            let median_export = export_prices[export_prices.len() / 2];

            // 1st percentile of import, capped at median_export
            let idx_charge = ((import_prices.len() - 1) as f64 * 0.01) as usize;
            let p1_import = import_prices[idx_charge];
            let charge_val = p1_import.min(median_export);
            let suggest_charge = (charge_val * 10.0).round() / 10.0;

            // 99th percentile of export, floored at 3x median_import
            let idx_discharge = ((export_prices.len() - 1) as f64 * 0.99) as usize;
            let p99_export = export_prices[idx_discharge];
            let discharge_val = p99_export.max(median_import * 3.0);
            let suggest_discharge = (discharge_val * 10.0).round() / 10.0;

            // Ensure charge < discharge
            let mut final_charge = suggest_charge;
            if final_charge >= suggest_discharge {
                final_charge = suggest_discharge - 1.0;
            }

            (Some(final_charge), Some(suggest_discharge))
        } else {
            (None, None)
        };

    let (
        no_battery_res,
        baseline_res,
        auto_res,
        smart_heuristic_res,
        lookahead_mpc_res,
        adaptive_peak_res,
        mpc_arbitrage_res,
        evolved_res,
    ) = threads_res;

    let timestamps = records.iter().map(|r| r.timestamp).collect();
    let solar_history = records.iter().map(|r| r.solar_power_w as f32).collect();
    let load_history = records.iter().map(|r| r.load_power_w as f32).collect();
    let dates = records
        .iter()
        .map(|r| r.dt_local.date_naive().to_string())
        .collect();
    let time_labels = records
        .iter()
        .map(|r| r.dt_local.format("%H:%M").to_string())
        .collect();

    Ok(SimulationResponse {
        start_date,
        end_date,
        records_simulated,
        total_solar_kwh,
        total_usage_kwh,
        no_battery: no_battery_res,
        baseline: baseline_res,
        auto: auto_res,
        smart_heuristic: smart_heuristic_res,
        lookahead_mpc: lookahead_mpc_res,
        adaptive_peak: adaptive_peak_res,
        mpc_arbitrage: mpc_arbitrage_res,
        evolved_heuristic: evolved_res,
        suggest_charge_threshold,
        suggest_discharge_threshold,
        daily_solar,
        daily_usage,
        timestamps,
        solar_history,
        load_history,
        dates,
        time_labels,
    })
}

pub(super) fn get_demand_window(
    config: Option<&SolaxBatteryControlConfig>,
) -> Option<(NaiveTime, NaiveTime)> {
    let bc = config?;
    let demand = bc.demand.as_ref()?;
    let start = parse_time(&demand.start)?;
    let end = parse_time(&demand.end)?;
    Some((start, end))
}

pub(super) fn is_time_in_window(now_time: NaiveTime, start: NaiveTime, end: NaiveTime) -> bool {
    if start < end {
        now_time >= start && now_time < end
    } else {
        !(now_time >= end && now_time < start)
    }
}

// --- Weather & Solar Forecast Logic ---
