use crate::config::{BatteryControlInverter, BatteryControlPeriod, SolaxBatteryControlConfig};
use chrono::{Datelike, NaiveTime, TimeZone, Timelike, Utc};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::Mutex;
use tokio::time::Duration;
use tokio_util::sync::CancellationToken;

fn parse_timezone_offset(tz_str: &str) -> chrono::FixedOffset {
    let mut seconds = 0;
    let tz_trimmed = tz_str.trim();

    let is_posix = if let Some(first_char) = tz_trimmed.chars().next() {
        first_char.is_alphabetic()
            && !tz_trimmed.to_uppercase().starts_with("UTC")
            && !tz_trimmed.to_uppercase().starts_with("GMT")
    } else {
        false
    };

    let tz_upper = tz_trimmed.to_uppercase();
    let search_str = if tz_upper.starts_with("UTC") || tz_upper.starts_with("GMT") {
        &tz_trimmed[3..]
    } else {
        tz_trimmed
    };

    let mut sign = 1;
    let mut offset_str = "";

    if let Some(pos) = search_str.find(|c: char| c == '+' || c == '-' || c.is_ascii_digit()) {
        let remainder = &search_str[pos..];
        if let Some(stripped) = remainder.strip_prefix('+') {
            sign = 1;
            offset_str = stripped;
        } else if let Some(stripped) = remainder.strip_prefix('-') {
            sign = -1;
            offset_str = stripped;
        } else {
            sign = 1;
            offset_str = remainder;
        }
    }

    if is_posix {
        sign = -sign;
    }

    if !offset_str.is_empty() {
        if offset_str.contains(':') {
            let parts: Vec<&str> = offset_str.split(':').collect();
            if let Ok(hours) = parts[0].trim().parse::<i32>() {
                let minutes = parts
                    .get(1)
                    .and_then(|m| m.trim().parse::<i32>().ok())
                    .unwrap_or(0);
                seconds = sign * (hours * 3600 + minutes * 60);
            }
        } else if offset_str.contains('.') {
            if let Ok(val) = offset_str.parse::<f64>() {
                seconds = (sign as f64 * val * 3600.0) as i32;
            }
        } else {
            if let Ok(hours) = offset_str.trim().parse::<i32>() {
                seconds = sign * hours * 3600;
            }
        }
    }

    chrono::FixedOffset::east_opt(seconds)
        .unwrap_or_else(|| chrono::FixedOffset::east_opt(0).unwrap())
}

pub fn get_timezone_offset(tz_str: Option<&str>) -> chrono::FixedOffset {
    if let Some(tz) = tz_str {
        parse_timezone_offset(tz)
    } else {
        use chrono::Offset;
        chrono::Local::now().offset().fix()
    }
}

#[derive(Debug, Clone, Default)]
pub struct InverterState {
    pub battery_capacity: u8,
    pub battery_power: f64,
    pub pv1_power: f64,
    pub pv2_power: f64,
    pub measured_power: f64,
    pub discharge_power: f64,
    pub bms_max_charge_current: Option<f64>,
    pub battery_voltage: Option<f64>,
    pub has_telemetry: bool,
}

impl InverterState {
    pub fn has_telemetry(&self) -> bool {
        self.has_telemetry
            || self.battery_capacity > 0
            || self.pv1_power != 0.0
            || self.pv2_power != 0.0
            || self.battery_power != 0.0
            || self.measured_power != 0.0
    }
}

#[derive(Debug, Clone)]
pub struct HistoryRecord {
    pub timestamp: i64,
    pub topic: String,
    pub value: f64,
}

pub fn init_history_db(db_path: &str) -> Result<(), rusqlite::Error> {
    crate::database::init_history_db(db_path)
}

fn get_price_history(
    db_path: &str,
    topic: &str,
    since_timestamp: i64,
) -> Result<Vec<f64>, rusqlite::Error> {
    crate::database::get_price_history(db_path, topic, since_timestamp)
}

fn calculate_percentiles(mut values: Vec<f64>) -> (f64, f64) {
    if values.is_empty() {
        return (0.0, 0.0);
    }
    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = values.len();
    let idx_30 = (n as f64 * 0.3).round() as usize;
    let idx_70 = (n as f64 * 0.7).round() as usize;
    let p30 = values[idx_30.min(n - 1)];
    let p70 = values[idx_70.min(n - 1)];
    (p30, p70)
}

pub fn calculate_price_thresholds(
    db_path: &str,
) -> Result<crate::web_server::PriceThresholds, rusqlite::Error> {
    let one_week_ago = Utc::now().timestamp() - (7 * 24 * 3600);

    // Import prices
    let import_prices =
        get_price_history(db_path, "tariff/import_price", one_week_ago).unwrap_or_default();
    let (import_30, import_70) = if import_prices.len() >= 10 {
        calculate_percentiles(import_prices)
    } else {
        (15.0, 35.0) // fallback
    };

    // Export prices
    let export_prices =
        get_price_history(db_path, "tariff/export_price", one_week_ago).unwrap_or_default();
    let (export_30, export_70) = if export_prices.len() >= 10 {
        calculate_percentiles(export_prices)
    } else {
        (5.0, 15.0) // fallback
    };

    Ok(crate::web_server::PriceThresholds {
        import_30,
        import_70,
        export_30,
        export_70,
    })
}

pub fn calculate_inferred_battery_capacity(db_path: &str, inverter_name: &str) -> Option<f64> {
    let capacity_topic = format!("{}/Battery Capacity", inverter_name);
    let power_topic = format!("{}/Battery Power", inverter_name);
    let ninety_days_ago = Utc::now().timestamp() - (90 * 24 * 3600);

    let mut rows = match crate::database::get_telemetry_history_multiple_topics(
        db_path,
        &capacity_topic,
        &power_topic,
        ninety_days_ago,
    ) {
        Ok(r) => r,
        Err(e) => {
            eprintln!(
                "Failed to fetch database rows for capacity inference: {}",
                e
            );
            return None;
        }
    };

    if rows.is_empty() {
        if let Ok(r) = crate::database::get_telemetry_history_multiple_topics(
            db_path,
            &capacity_topic,
            &power_topic,
            0,
        ) {
            rows = r;
        }
    }

    // We process the records sequentially
    let mut current_soc: Option<f64> = None;
    let mut current_power: Option<f64> = None;
    let mut last_timestamp: Option<i64> = None;

    #[derive(PartialEq, Clone, Copy)]
    enum CycleDirection {
        Charging,
        Discharging,
    }

    let mut cycle_direction: Option<CycleDirection> = None;
    let mut cycle_start_soc: Option<f64> = None;
    let mut cycle_energy_wh: f64 = 0.0;

    let mut inferred_capacities: Vec<f64> = Vec::new();

    const EFFICIENCY_CHARGE: f64 = 0.95;
    const EFFICIENCY_DISCHARGE: f64 = 0.95;

    for (ts, topic, val) in rows {
        if topic == capacity_topic {
            current_soc = Some(val);
        } else if topic == power_topic {
            current_power = Some(val);
        }

        if let (Some(soc), Some(p), Some(last_ts)) = (current_soc, current_power, last_timestamp) {
            let dt = (ts - last_ts) as f64 / 3600.0; // hours
            if dt > 0.0 && dt < 0.2 {
                // max 12 mins gap
                let energy_wh = p * dt;

                if p < -50.0 {
                    // Charging
                    match cycle_direction {
                        Some(CycleDirection::Charging) => {
                            cycle_energy_wh += -energy_wh;
                        }
                        _ => {
                            // Finalize previous discharging cycle if any
                            if cycle_direction == Some(CycleDirection::Discharging) {
                                if let Some(start_soc) = cycle_start_soc {
                                    let delta_soc = start_soc - soc;
                                    if delta_soc >= 20.0 {
                                        let cap = cycle_energy_wh
                                            / (10.0 * delta_soc * EFFICIENCY_DISCHARGE);
                                        if cap > 1.0 && cap < 100.0 {
                                            inferred_capacities.push(cap);
                                        }
                                    }
                                }
                            }
                            // Start new charging cycle
                            cycle_direction = Some(CycleDirection::Charging);
                            cycle_start_soc = Some(soc);
                            cycle_energy_wh = -energy_wh;
                        }
                    }
                } else if p > 50.0 {
                    // Discharging
                    match cycle_direction {
                        Some(CycleDirection::Discharging) => {
                            cycle_energy_wh += energy_wh;
                        }
                        _ => {
                            // Finalize previous charging cycle if any
                            if cycle_direction == Some(CycleDirection::Charging) {
                                if let Some(start_soc) = cycle_start_soc {
                                    let delta_soc = soc - start_soc;
                                    if delta_soc >= 20.0 {
                                        let cap = (cycle_energy_wh * EFFICIENCY_CHARGE)
                                            / (10.0 * delta_soc);
                                        if cap > 1.0 && cap < 100.0 {
                                            inferred_capacities.push(cap);
                                        }
                                    }
                                }
                            }
                            // Start new discharging cycle
                            cycle_direction = Some(CycleDirection::Discharging);
                            cycle_start_soc = Some(soc);
                            cycle_energy_wh = energy_wh;
                        }
                    }
                } else {
                    // Near zero / Idle
                    if dt > 0.16 {
                        if let Some(dir) = cycle_direction {
                            if let Some(start_soc) = cycle_start_soc {
                                match dir {
                                    CycleDirection::Charging => {
                                        let delta_soc = soc - start_soc;
                                        if delta_soc >= 20.0 {
                                            let cap = (cycle_energy_wh * EFFICIENCY_CHARGE)
                                                / (10.0 * delta_soc);
                                            if cap > 1.0 && cap < 100.0 {
                                                inferred_capacities.push(cap);
                                            }
                                        }
                                    }
                                    CycleDirection::Discharging => {
                                        let delta_soc = start_soc - soc;
                                        if delta_soc >= 20.0 {
                                            let cap = cycle_energy_wh
                                                / (10.0 * delta_soc * EFFICIENCY_DISCHARGE);
                                            if cap > 1.0 && cap < 100.0 {
                                                inferred_capacities.push(cap);
                                            }
                                        }
                                    }
                                }
                            }
                            cycle_direction = None;
                            cycle_start_soc = None;
                            cycle_energy_wh = 0.0;
                        }
                    }
                }
            } else if dt >= 0.2 {
                // Large gap, finalize any active cycle
                if let Some(dir) = cycle_direction {
                    if let Some(start_soc) = cycle_start_soc {
                        match dir {
                            CycleDirection::Charging => {
                                let delta_soc = soc - start_soc;
                                if delta_soc >= 20.0 {
                                    let cap =
                                        (cycle_energy_wh * EFFICIENCY_CHARGE) / (10.0 * delta_soc);
                                    if cap > 1.0 && cap < 100.0 {
                                        inferred_capacities.push(cap);
                                    }
                                }
                            }
                            CycleDirection::Discharging => {
                                let delta_soc = start_soc - soc;
                                if delta_soc >= 20.0 {
                                    let cap =
                                        cycle_energy_wh / (10.0 * delta_soc * EFFICIENCY_DISCHARGE);
                                    if cap > 1.0 && cap < 100.0 {
                                        inferred_capacities.push(cap);
                                    }
                                }
                            }
                        }
                    }
                    cycle_direction = None;
                    cycle_start_soc = None;
                    cycle_energy_wh = 0.0;
                }
            }
        }
        last_timestamp = Some(ts);
    }

    // Finalize any remaining cycle at the end of the history
    if let (Some(dir), Some(start_soc), Some(soc)) = (cycle_direction, cycle_start_soc, current_soc)
    {
        match dir {
            CycleDirection::Charging => {
                let delta_soc = soc - start_soc;
                if delta_soc >= 20.0 {
                    let cap = (cycle_energy_wh * EFFICIENCY_CHARGE) / (10.0 * delta_soc);
                    if cap > 1.0 && cap < 100.0 {
                        inferred_capacities.push(cap);
                    }
                }
            }
            CycleDirection::Discharging => {
                let delta_soc = start_soc - soc;
                if delta_soc >= 20.0 {
                    let cap = cycle_energy_wh / (10.0 * delta_soc * EFFICIENCY_DISCHARGE);
                    if cap > 1.0 && cap < 100.0 {
                        inferred_capacities.push(cap);
                    }
                }
            }
        }
    }

    if inferred_capacities.is_empty() {
        None
    } else {
        let sum: f64 = inferred_capacities.iter().sum();
        let avg = sum / inferred_capacities.len() as f64;
        Some(avg)
    }
}

pub fn load_cached_battery_capacities(db_path: &str, inverters: &[String]) -> HashMap<String, f64> {
    let _ = crate::database::init_history_db(db_path);
    let mut caps = HashMap::new();

    for inv_name in inverters {
        if let Some(cached_cap) =
            crate::database::get_latest_inferred_battery_capacity(db_path, inv_name)
        {
            println!(
                "Loaded cached battery capacity for inverter [{}]: {:.2} kWh",
                inv_name, cached_cap
            );
            caps.insert(inv_name.clone(), cached_cap);
            let mut status = crate::web_server::get_system_status_lock();
            let inv_status = status.inverters.entry(inv_name.clone()).or_default();
            inv_status.calculated_battery_capacity = Some(cached_cap);
        }
    }
    caps
}

pub fn recalculate_and_store_inferred_capacities(db_path: &str, inverters: &[String]) {
    let db_path_owned = db_path.to_string();
    let inverters_owned = inverters.to_vec();
    std::thread::spawn(move || {
        let num_cpus = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1);
        let max_threads = num_cpus.saturating_sub(1).max(1);
        println!(
            "Calculating inferred battery capacities from SQLite history in background (limiting concurrency to {} worker threads out of {} CPUs)...",
            max_threads, num_cpus
        );

        let mut results = Vec::new();
        for chunk in inverters_owned.chunks(max_threads) {
            std::thread::scope(|s| {
                let mut handles = Vec::new();
                for inv_name in chunk {
                    let inv_name_clone = inv_name.clone();
                    let db_path_ref = &db_path_owned;
                    let handle = s.spawn(move || {
                        let cap = calculate_inferred_battery_capacity(db_path_ref, &inv_name_clone);
                        (inv_name_clone, cap)
                    });
                    handles.push(handle);
                }
                for handle in handles {
                    if let Ok(res) = handle.join() {
                        results.push(res);
                    }
                }
            });
        }

        for (inv_name, cap_opt) in results {
            if let Some(cap) = cap_opt {
                println!(
                    "Inferred battery capacity for inverter [{}]: {:.2} kWh",
                    inv_name, cap
                );
                let mut status = crate::web_server::get_system_status_lock();
                let inv_status = status.inverters.entry(inv_name.clone()).or_default();
                inv_status.calculated_battery_capacity = Some(cap);
                if let Err(e) =
                    crate::database::save_inferred_battery_capacity(&db_path_owned, &inv_name, cap)
                {
                    eprintln!(
                        "Failed to save inferred battery capacity for [{}]: {}",
                        inv_name, e
                    );
                }
            } else {
                println!(
                    "Not enough history/data to infer battery capacity for inverter [{}]",
                    inv_name
                );
            }
        }
    });
}

pub fn update_all_inferred_capacities(db_path: &str, inverters: &[String]) -> HashMap<String, f64> {
    load_cached_battery_capacities(db_path, inverters)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerManagerMode {
    Auto,
    ChargeBatteries,
    MaximumFeedin,
    SmartHeuristic,
    AdaptivePeakShaving,
    MpcOptimizer,
    MpcArbitrage,
    EvolvedHeuristic,
}

impl std::fmt::Display for PowerManagerMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PowerManagerMode::Auto => write!(f, "Auto"),
            PowerManagerMode::ChargeBatteries => write!(f, "ChargeBatteries"),
            PowerManagerMode::MaximumFeedin => write!(f, "MaximumFeedin"),
            PowerManagerMode::SmartHeuristic => write!(f, "SmartHeuristic"),
            PowerManagerMode::AdaptivePeakShaving => write!(f, "AdaptivePeakShaving"),
            PowerManagerMode::MpcOptimizer => write!(f, "MpcOptimizer"),
            PowerManagerMode::MpcArbitrage => write!(f, "MpcArbitrage"),
            PowerManagerMode::EvolvedHeuristic => write!(f, "EvolvedHeuristic"),
        }
    }
}

impl std::str::FromStr for PowerManagerMode {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let clean = s.trim().to_lowercase().replace(['_', ' ', '-'], "");
        match clean.as_str() {
            "auto" => Ok(PowerManagerMode::Auto),
            "chargebatteries" | "charge" => Ok(PowerManagerMode::ChargeBatteries),
            "maximumfeedin" | "maxfeedin" | "maximum" | "max" => {
                Ok(PowerManagerMode::MaximumFeedin)
            }
            "smartheuristic" | "smart" | "heuristic" => Ok(PowerManagerMode::SmartHeuristic),
            "adaptivepeakshaving" | "adaptive" | "peakshaving" | "shaving" => {
                Ok(PowerManagerMode::AdaptivePeakShaving)
            }
            "mpcoptimizer" | "mpc" | "optimizer" => Ok(PowerManagerMode::MpcOptimizer),
            "mpcarbitrage" | "arbitrage" => Ok(PowerManagerMode::MpcArbitrage),
            "evolvedheuristic" | "evolved" => Ok(PowerManagerMode::EvolvedHeuristic),
            _ => Err(()),
        }
    }
}

struct CachedValue<T> {
    value: Option<T>,
    updated_at: Option<std::time::Instant>,
}

impl<T> Default for CachedValue<T> {
    fn default() -> Self {
        Self {
            value: None,
            updated_at: None,
        }
    }
}

impl<T> CachedValue<T> {
    fn get_if_fresh(&self, ttl: std::time::Duration) -> Option<&T> {
        match (&self.value, self.updated_at) {
            (Some(val), Some(ts)) if ts.elapsed() < ttl => Some(val),
            _ => None,
        }
    }

    fn set(&mut self, val: T) {
        self.value = Some(val);
        self.updated_at = Some(std::time::Instant::now());
    }

    fn clear(&mut self) {
        self.value = None;
        self.updated_at = None;
    }

    #[cfg(test)]
    fn is_some(&self) -> bool {
        self.value.is_some()
    }

    #[cfg(test)]
    fn is_none(&self) -> bool {
        self.value.is_none()
    }
}

struct AmberTariffParams {
    negative_export_prevent: bool,
    low_price_charge: bool,
    low_price_threshold: f64,
    high_price_discharge: bool,
    high_price_threshold: f64,
    high_price_dynamic: bool,
    high_price_reserve_soc: Option<u8>,
    high_price_floor: Option<f64>,
}

pub struct PowerManager {
    config: SolaxBatteryControlConfig,
    _base_topic: String,
    phase_power: [f64; 16],
    total_power: f64,
    assist_needed: HashMap<String, bool>,
    total_discharge_power: f64,
    max_total_charge_power: f64,
    max_total_discharge_power: f64,
    inverters: HashMap<String, InverterState>,
    config_inverters_count: usize,
    linked_batteries: bool,
    pub mode: PowerManagerMode,
    pub grid_target: f64,
    pub tariff_manager: Arc<crate::tariff_manager::TariffManager>,
    last_regulation_update: std::time::Instant,
    pub db_path: String,
    cached_metrics: CachedValue<(f64, f64, f64, f64, f64)>,
    cached_solar_forecast: CachedValue<(chrono::NaiveDate, f64)>,
    cached_monthly_peak: CachedValue<((i32, u32), f64)>,
    phase_discharge_power: [f64; 16],
    commanded_powers: HashMap<String, i32>,
    pub low_capacity_state: HashMap<String, bool>,
    pub battery_total_cost: f64,
    pub battery_energy_kwh: f64,
    pub inferred_battery_capacities: HashMap<String, f64>,
    last_mode: Option<PowerManagerMode>,
    last_grid_target: Option<f64>,
    last_period_name: Option<String>,
    high_price_discharge_active: bool,
    last_high_price_discharge_end: Option<std::time::Instant>,
    cached_overnight_load_kwh: CachedValue<f64>,
    pub battery_throughput_kwh: f64,
    pub estimated_wear_cost_cents: f64,
    pub last_decision_trace: Option<crate::web_server::ControlDecisionTrace>,
    last_energy_to_dump_kwh: Option<f64>,
    last_expected_load_until_solar_kwh: Option<f64>,
    last_forecast_peak_export: Option<f64>,
    last_command_published: HashMap<String, (i32, std::time::Instant)>,
}

impl PowerManager {
    fn should_evolved_pre_charge(
        &mut self,
        demand_window: Option<(NaiveTime, NaiveTime)>,
        hour: u32,
        eh_config: &crate::config::EvolvedHeuristicConfig,
        import_rate: f64,
        avg_soc: f64,
    ) -> bool {
        let end_h = demand_window.map(|(start, _)| start.hour()).unwrap_or(15);
        let pc_start = eh_config.pre_charge_start_hour;
        let is_pre_charge_window = if pc_start <= end_h {
            hour >= pc_start && hour < end_h
        } else {
            hour >= pc_start || hour < end_h
        };
        let today_forecast_kwh = self.get_today_solar_forecast_kwh();
        let effective_soc_limit = (eh_config.pre_charge_soc_limit
            * (1.0 - today_forecast_kwh * eh_config.forecast_solar_weight))
            .max(0.0);
        is_pre_charge_window
            && import_rate < eh_config.pre_charge_price_threshold
            && (avg_soc / 100.0) < effective_soc_limit
    }

    pub fn get_today_solar_forecast_kwh(&mut self) -> f64 {
        let tz_offset = get_timezone_offset(self.config.timezone.as_deref());
        let now = chrono::Utc::now().with_timezone(&tz_offset);
        let today_date = now.date_naive();

        if let Some(&(cached_date, val)) = self
            .cached_solar_forecast
            .get_if_fresh(std::time::Duration::from_secs(300))
        {
            if cached_date == today_date {
                return val;
            }
        }

        let start_dt = today_date
            .and_hms_opt(0, 0, 0)
            .unwrap()
            .and_local_timezone(tz_offset)
            .single()
            .map(|dt| dt.timestamp())
            .unwrap_or(0);
        let end_dt = today_date
            .and_hms_opt(23, 59, 59)
            .unwrap()
            .and_local_timezone(tz_offset)
            .single()
            .map(|dt| dt.timestamp())
            .unwrap_or(0);

        let mut expected_solar_kwh = 0.0;
        if let Ok(records) =
            crate::database::load_solar_forecast_range(&self.db_path, start_dt, end_dt)
        {
            let mut prev_ts = None;
            let mut sum_kwh = 0.0;
            for (ts, val) in records {
                if let Some(pts) = prev_ts {
                    let diff = (ts - pts) as f64 / 3600.0;
                    if diff > 0.0 && diff <= 2.0 {
                        sum_kwh += (val / 1000.0) * diff;
                    }
                }
                prev_ts = Some(ts);
            }
            expected_solar_kwh = sum_kwh;
        }

        self.cached_solar_forecast
            .set((today_date, expected_solar_kwh));
        expected_solar_kwh
    }

    pub fn get_remaining_solar_forecast_kwh(&mut self) -> f64 {
        let tz_offset = get_timezone_offset(self.config.timezone.as_deref());
        let now = chrono::Utc::now().with_timezone(&tz_offset);
        let now_ts = now.timestamp();
        let today_date = now.date_naive();

        let end_dt = today_date
            .and_hms_opt(23, 59, 59)
            .unwrap()
            .and_local_timezone(tz_offset)
            .single()
            .map(|dt| dt.timestamp())
            .unwrap_or(now_ts);

        if end_dt <= now_ts {
            return 0.0;
        }

        let mut expected_solar_kwh = 0.0;
        if let Ok(records) =
            crate::database::load_solar_forecast_range(&self.db_path, now_ts, end_dt)
        {
            let mut prev_ts = None;
            let mut sum_kwh = 0.0;
            for (ts, val) in records {
                if let Some(pts) = prev_ts {
                    let diff = (ts - pts) as f64 / 3600.0;
                    if diff > 0.0 && diff <= 2.0 {
                        sum_kwh += (val / 1000.0) * diff;
                    }
                }
                prev_ts = Some(ts);
            }
            expected_solar_kwh = sum_kwh;
        }

        expected_solar_kwh
    }

    pub fn calculate_forecast_adjusted_min_soc(
        &mut self,
        base_min_soc: f64,
        hard_min_soc: f64,
        total_capacity_kwh: f64,
    ) -> (f64, f64, Option<f64>) {
        let remaining_solar_kwh = self.get_remaining_solar_forecast_kwh();
        if !self.config.forecast_soc_enabled || total_capacity_kwh <= 0.0 {
            return (base_min_soc, remaining_solar_kwh, None);
        }

        let safety = self
            .config
            .forecast_solar_safety_factor
            .unwrap_or(0.8)
            .clamp(0.0, 1.5);
        let usable_solar_kwh = remaining_solar_kwh * safety;

        let tz_offset = get_timezone_offset(self.config.timezone.as_deref());
        let today_date = chrono::Utc::now().with_timezone(&tz_offset).date_naive();
        let end_of_today_ts = today_date
            .and_hms_opt(23, 59, 59)
            .unwrap()
            .and_local_timezone(tz_offset)
            .single()
            .map(|dt| dt.timestamp())
            .unwrap_or(0);

        let expected_load_kwh = self.get_expected_household_load_until(end_of_today_ts);
        let surplus_kwh = (usable_solar_kwh - expected_load_kwh).max(0.0);
        let surplus_soc_pct = (surplus_kwh / total_capacity_kwh) * 100.0;
        let adjusted = (base_min_soc - surplus_soc_pct).max(hard_min_soc);

        (adjusted, remaining_solar_kwh, Some(adjusted))
    }

    pub fn calculate_next_solar_generation_start(&self) -> i64 {
        let tz_offset = get_timezone_offset(self.config.timezone.as_deref());
        let now = chrono::Utc::now().with_timezone(&tz_offset);
        let now_ts = now.timestamp();

        // 1. If Open-Meteo solar forecast points exist in the database, use them
        let three_days_ahead = now_ts + 3 * 86400;
        if let Ok(records) =
            crate::database::load_solar_forecast_range(&self.db_path, now_ts, three_days_ahead)
        {
            if !records.is_empty() {
                let is_daytime = records.first().is_some_and(|(_, w)| *w > 50.0);
                let mut sunset_seen = !is_daytime;
                for (ts, val) in records {
                    if !sunset_seen {
                        if val <= 50.0 {
                            sunset_seen = true;
                        }
                    } else if val > 100.0 {
                        return ts;
                    }
                }
            }
        }

        // 2. Otherwise use configured solar_generation_start or default to 06:00:00
        let configured_start = if let Some(crate::config::TariffConfig::Amber {
            solar_generation_start,
            ..
        }) = &self.config.tariff
        {
            solar_generation_start.as_deref()
        } else {
            None
        };

        let default_solar_time = chrono::NaiveTime::from_hms_opt(6, 0, 0).unwrap();
        let solar_time = configured_start
            .and_then(parse_time)
            .unwrap_or(default_solar_time);

        if now.time() < solar_time {
            // Next solar generation period is today
            now.date_naive()
                .and_time(solar_time)
                .and_local_timezone(tz_offset)
                .single()
                .map(|dt| dt.timestamp())
                .unwrap_or(now_ts + 86400)
        } else {
            // Next solar generation period is tomorrow
            (now.date_naive() + chrono::Duration::days(1))
                .and_time(solar_time)
                .and_local_timezone(tz_offset)
                .single()
                .map(|dt| dt.timestamp())
                .unwrap_or(now_ts + 86400)
        }
    }

    pub fn new(config: SolaxBatteryControlConfig, base_topic: String) -> Self {
        let mut max_total_charge = 0.0;
        let mut max_total_discharge = 0.0;
        let mut assist_needed = HashMap::new();
        let mut inverters = HashMap::new();

        for (name, inv_cfg) in &config.inverter {
            max_total_charge += inv_cfg.max_charge;
            max_total_discharge += inv_cfg.max_discharge;
            assist_needed.insert(name.clone(), false);
            inverters.insert(name.clone(), InverterState::default());
        }

        let inverters_count = config.inverter.len();
        let linked_batteries = config.linked_batteries;

        let mode = config
            .initial_mode
            .as_ref()
            .and_then(|m| m.parse::<PowerManagerMode>().ok())
            .unwrap_or(PowerManagerMode::Auto);
        let grid_target = config.grid_target.unwrap_or(0.0);
        let tariff_manager = Arc::new(crate::tariff_manager::TariffManager::new(
            config.tariff.clone(),
        ));

        PowerManager {
            config,
            _base_topic: base_topic,
            phase_power: [0.0; 16],
            total_power: 0.0,
            assist_needed,
            total_discharge_power: 0.0,
            max_total_charge_power: max_total_charge,
            max_total_discharge_power: max_total_discharge,
            inverters,
            config_inverters_count: inverters_count,
            linked_batteries,
            mode,
            grid_target,
            tariff_manager,
            last_regulation_update: std::time::Instant::now() - std::time::Duration::from_secs(10),
            db_path: "config.db".to_string(),
            cached_metrics: CachedValue::default(),
            cached_solar_forecast: CachedValue::default(),
            cached_monthly_peak: CachedValue::default(),
            phase_discharge_power: [0.0; 16],
            commanded_powers: HashMap::new(),
            low_capacity_state: HashMap::new(),
            battery_total_cost: 0.0,
            battery_energy_kwh: 0.0,
            inferred_battery_capacities: HashMap::new(),
            last_mode: None,
            last_grid_target: None,
            last_period_name: None,
            high_price_discharge_active: false,
            last_high_price_discharge_end: None,
            cached_overnight_load_kwh: CachedValue::default(),
            battery_throughput_kwh: 0.0,
            estimated_wear_cost_cents: 0.0,
            last_decision_trace: None,
            last_energy_to_dump_kwh: None,
            last_expected_load_until_solar_kwh: None,
            last_forecast_peak_export: None,
            last_command_published: HashMap::new(),
        }
    }

    /// Estimates household consumption (kWh) between now and `solar_cutoff_ts`
    /// from the past 24 hours of `aggregate/Usage` telemetry (cached 5 mins).
    fn get_expected_household_load_until(&mut self, solar_cutoff_ts: i64) -> f64 {
        if let Some(&val) = self
            .cached_overnight_load_kwh
            .get_if_fresh(std::time::Duration::from_secs(300))
        {
            return val;
        }
        let tz_offset = get_timezone_offset(self.config.timezone.as_deref());
        let now = chrono::Utc::now().with_timezone(&tz_offset);
        let now_ts = now.timestamp();
        if solar_cutoff_ts <= now_ts {
            self.cached_overnight_load_kwh.set(0.0);
            return 0.0;
        }
        let since = now_ts - 86400;
        let rows =
            match crate::database::get_telemetry_history(&self.db_path, "aggregate/Usage", since) {
                Ok(r) if r.len() >= 2 => r,
                _ => {
                    self.cached_overnight_load_kwh.set(0.0);
                    return 0.0;
                }
            };

        let horizon_secs = solar_cutoff_ts - now_ts;
        let full_day = horizon_secs > 86400;

        let start_time = now.time();
        let end_time = chrono::Utc
            .timestamp_opt(solar_cutoff_ts, 0)
            .single()
            .map(|utc| utc.with_timezone(&tz_offset).time())
            .unwrap_or(start_time);

        let mut total_kwh = 0.0;
        for i in 0..rows.len() - 1 {
            let (ts, val) = rows[i];
            let next_ts = rows[i + 1].0;
            let dt_hours = (next_ts - ts) as f64 / 3600.0;
            if dt_hours <= 0.0 || dt_hours > 1.0 {
                continue;
            }
            if full_day {
                total_kwh += (val.max(0.0) / 1000.0) * dt_hours;
            } else if let Some(utc) = chrono::Utc.timestamp_opt(ts, 0).single() {
                let t = utc.with_timezone(&tz_offset).time();
                if is_time_in_window(t, start_time, end_time) {
                    total_kwh += (val.max(0.0) / 1000.0) * dt_hours;
                }
            }
        }
        if full_day {
            total_kwh *= horizon_secs as f64 / 86400.0;
        }
        self.cached_overnight_load_kwh.set(total_kwh);
        total_kwh
    }

    /// Feedforward + EMA regulation toward `self.grid_target`.
    /// Uses `actual_battery_power + (total_power - grid_target)` as the net demand
    /// estimate, smoothed with an EMA (alpha = 0.25) to avoid double-counting
    /// between fast inverter telemetry and slower MQTT meter updates.
    fn regulate_grid_target(&mut self, min_discharge: f64, max_discharge: f64) -> f64 {
        let now = std::time::Instant::now();
        if now
            .duration_since(self.last_regulation_update)
            .as_secs_f64()
            >= 1.0
        {
            let actual_battery_power: f64 = self
                .config
                .inverter
                .iter()
                .filter(|(_, cfg)| cfg.has_battery())
                .map(|(name, _)| {
                    self.inverters
                        .get(name)
                        .map(|s| s.battery_power)
                        .unwrap_or(0.0)
                })
                .sum();
            let total_error = self.total_power - self.grid_target;
            let instant_demand = actual_battery_power + total_error;
            let alpha = 0.25;
            self.total_discharge_power =
                (1.0 - alpha) * self.total_discharge_power + alpha * instant_demand;
        }
        self.total_discharge_power = self
            .total_discharge_power
            .clamp(min_discharge, max_discharge);
        self.total_discharge_power
    }

    /// Evaluates whether high-price dynamic discharge should be active, applying
    /// a 2 c/kWh hysteresis band (clamped at floor_price) while discharging so
    /// threshold ratcheting as SoC drops doesn't prematurely cut off the dump.
    fn extract_amber_config(&self) -> AmberTariffParams {
        if let Some(crate::config::TariffConfig::Amber {
            negative_export_prevent,
            low_price_charge,
            low_price_threshold,
            high_price_discharge,
            high_price_threshold,
            high_price_dynamic,
            high_price_reserve_soc,
            high_price_floor,
            ..
        }) = self.tariff_manager.config()
        {
            AmberTariffParams {
                negative_export_prevent: *negative_export_prevent,
                low_price_charge: *low_price_charge,
                low_price_threshold: *low_price_threshold,
                high_price_discharge: *high_price_discharge,
                high_price_threshold: *high_price_threshold,
                high_price_dynamic: *high_price_dynamic,
                high_price_reserve_soc: *high_price_reserve_soc,
                high_price_floor: *high_price_floor,
            }
        } else {
            AmberTariffParams {
                negative_export_prevent: false,
                low_price_charge: false,
                low_price_threshold: 15.0,
                high_price_discharge: false,
                high_price_threshold: 30.0,
                high_price_dynamic: false,
                high_price_reserve_soc: None,
                high_price_floor: None,
            }
        }
    }

    fn resolve_amber_discharge_flags(
        &mut self,
        amber: &AmberTariffParams,
        export_rate: f64,
        dynamic_threshold: Option<f64>,
    ) -> (bool, bool) {
        let effective_threshold = if amber.high_price_dynamic {
            dynamic_threshold.unwrap_or(amber.high_price_threshold)
        } else {
            amber.high_price_threshold
        };
        let is_high_price_discharge = self.check_high_price_discharge(
            amber.high_price_discharge,
            amber.high_price_dynamic,
            export_rate,
            effective_threshold,
            amber
                .high_price_floor
                .unwrap_or(15.0)
                .max(self.get_cycle_cost_cents()),
        );
        let negative_export_triggered = amber.negative_export_prevent && export_rate < 0.0;
        (is_high_price_discharge, negative_export_triggered)
    }

    fn check_high_price_discharge(
        &mut self,
        high_price_discharge: bool,
        high_price_dynamic: bool,
        export_rate: f64,
        effective_threshold: f64,
        floor_price: f64,
    ) -> bool {
        let was_active = self.high_price_discharge_active;
        let next_active = if !high_price_discharge {
            false
        } else if high_price_dynamic {
            if self.tariff_manager.get_dynamic_export_threshold().is_none() {
                false
            } else if was_active {
                let keep_threshold = (effective_threshold - 2.0).max(floor_price);
                export_rate >= keep_threshold
            } else {
                (export_rate * 10.0).round() >= (effective_threshold * 10.0).round()
            }
        } else {
            export_rate >= effective_threshold
        };
        if was_active && !next_active {
            self.last_high_price_discharge_end = Some(std::time::Instant::now());
        }
        self.high_price_discharge_active = next_active;
        next_active
    }

    pub fn get_cycle_cost_cents(&self) -> f64 {
        self.config
            .cycle_cost_cents
            .filter(|v| v.is_finite() && *v >= 0.0)
            .unwrap_or(0.0)
    }

    pub fn get_battery_unit_cost(&self, default_export_rate: f64) -> f64 {
        if self.battery_energy_kwh > 1e-6 {
            self.battery_total_cost / self.battery_energy_kwh
        } else {
            default_export_rate
        }
    }

    pub fn allow_auto_discharge(&self, rates: &crate::tariff_manager::CurrentTariffRates) -> bool {
        let cycle_cost = self.get_cycle_cost_cents();
        let unit_cost = self.get_battery_unit_cost(rates.export_rate);
        if let Some(margin) = self.config.auto_cost_margin {
            (unit_cost + cycle_cost + margin) <= rates.import_rate
        } else if cycle_cost > 0.0 {
            (unit_cost + cycle_cost) <= rates.import_rate
        } else {
            true
        }
    }

    pub fn update_battery_energy_tracking(
        &mut self,
        dt_hours: f64,
        rates: &crate::tariff_manager::CurrentTariffRates,
    ) {
        // Sync tracked battery_energy_kwh with actual physical battery SOC if uninitialized or zero
        if self.battery_energy_kwh <= 1e-6 {
            let (stored_kwh, _) = self.calculate_battery_kwh_and_soc();
            if stored_kwh > 1e-6 {
                self.battery_energy_kwh = stored_kwh;
                self.battery_total_cost = stored_kwh * rates.export_rate;
            }
        }

        let total_battery_power: f64 = self.inverters.values().map(|inv| inv.battery_power).sum();
        let mut charge_w = 0.0;
        let mut discharge_w = 0.0;
        if total_battery_power < 0.0 {
            charge_w = -total_battery_power;
            let charge_kwh = (charge_w / 1000.0) * dt_hours;

            // Direct grid import attribution (self.total_power > 0 represents grid import)
            let grid_import_w = self.total_power.max(0.0);
            let grid_charge_w = charge_w.min(grid_import_w);
            let solar_charge_w = (charge_w - grid_charge_w).max(0.0);

            let solar_kwh = (solar_charge_w / 1000.0) * dt_hours;
            let grid_kwh = (grid_charge_w / 1000.0) * dt_hours;
            let added_cost = solar_kwh * rates.export_rate + grid_kwh * rates.import_rate;
            self.battery_total_cost += added_cost;
            self.battery_energy_kwh += charge_kwh;
        } else if total_battery_power > 0.0 {
            discharge_w = total_battery_power;
            let discharge_kwh = (discharge_w / 1000.0) * dt_hours;
            let unit_cost = self.get_battery_unit_cost(rates.export_rate);
            let removed_cost = discharge_kwh * unit_cost;
            self.battery_energy_kwh = (self.battery_energy_kwh - discharge_kwh).max(0.0);
            self.battery_total_cost = (self.battery_total_cost - removed_cost).max(0.0);
            if self.battery_energy_kwh <= 1e-6 {
                self.battery_energy_kwh = 0.0;
                self.battery_total_cost = 0.0;
            }
        }

        let throughput_kwh = ((charge_w + discharge_w) / 1000.0) * dt_hours;
        self.battery_throughput_kwh += throughput_kwh;
        self.estimated_wear_cost_cents += throughput_kwh * self.get_cycle_cost_cents();

        let _ = crate::database::save_battery_energy_state(
            &self.db_path,
            self.battery_energy_kwh,
            self.battery_total_cost,
        );
    }

    pub fn calculate_battery_kwh_and_soc(&self) -> (f64, f64) {
        let mut total_stored_kwh = 0.0;
        let mut total_capacity_kwh = 0.0;

        for (name, inv_cfg) in &self.config.inverter {
            if !inv_cfg.has_battery() {
                continue;
            }
            let inv_state = self.inverters.get(name);
            let cap_kwh = self
                .inferred_battery_capacities
                .get(name)
                .copied()
                .or_else(|| inv_cfg.battery_capacity.filter(|&c| c > 0.0))
                .unwrap_or(13.8);
            let soc_pct = inv_state.map(|s| s.battery_capacity as f64).unwrap_or(0.0);

            let stored_kwh = (soc_pct / 100.0) * cap_kwh;
            total_stored_kwh += stored_kwh;
            total_capacity_kwh += cap_kwh;
        }

        let avg_soc = if total_capacity_kwh > 0.0 {
            (total_stored_kwh / total_capacity_kwh) * 100.0
        } else {
            0.0
        };

        (total_stored_kwh, avg_soc)
    }

    fn get_period(&self) -> Option<&BatteryControlPeriod> {
        let tz_offset = get_timezone_offset(self.config.timezone.as_deref());
        let now_time = chrono::Utc::now().with_timezone(&tz_offset).time();
        let now = NaiveTime::from_hms_opt(now_time.hour(), now_time.minute(), now_time.second())?;

        for period in self.config.period.values() {
            let start = parse_time(&period.start)?;
            let end = parse_time(&period.end)?;

            if start < end {
                if now >= start && now < end {
                    return Some(period);
                }
            } else {
                if !(now >= end && now < start) {
                    return Some(period);
                }
            }
        }
        None
    }

    fn check_low_capacity(
        &mut self,
        batteries: &[crate::battery_group::Battery],
        period: &BatteryControlPeriod,
    ) -> bool {
        let mut any_low = false;
        for b in batteries {
            let inv_state = self.inverters.get(&b.name);
            let has_telemetry = inv_state.map(|s| s.has_telemetry()).unwrap_or(false);
            if !has_telemetry {
                continue;
            }
            let was_low = self
                .low_capacity_state
                .get(&b.name)
                .copied()
                .unwrap_or(false);
            let hyst = period
                .min_charge_hysteresis
                .or(self.config.min_charge_hysteresis)
                .unwrap_or(3) as f64;

            let is_low = if was_low {
                b.current_soc_pct < b.min_soc_pct + hyst
            } else {
                b.current_soc_pct < b.min_soc_pct
            };

            self.low_capacity_state.insert(b.name.clone(), is_low);
            if is_low {
                any_low = true;
            }
        }
        any_low
    }

    #[allow(dead_code)]
    pub fn handle_meter_power(&mut self, total: f64, p1: f64, p2: f64, p3: f64) {
        self.total_power = total;
        self.phase_power[1] = p1;
        self.phase_power[2] = p2;
        self.phase_power[3] = p3;
    }

    pub fn handle_inverter_power(&mut self, name: &str, phase: usize, measured_power: f64) {
        if let Some(slot) = self.phase_power.get_mut(phase) {
            *slot = measured_power * -1.0;
            self.total_power = self.phase_power.iter().sum();
        } else {
            eprintln!(
                "Phase {} out of bounds (max 15) for inverter {}",
                phase, name
            );
        }
        if let Some(inv) = self.inverters.get_mut(name) {
            inv.measured_power = measured_power;
        }
    }

    fn should_handoff_to_self_use(
        &self,
        batteries: &[crate::battery_group::Battery],
        pv_power: f64,
        proposed_discharge_w: f64,
        negative_export_triggered: bool,
        period: &BatteryControlPeriod,
        rates: &crate::tariff_manager::CurrentTariffRates,
    ) -> bool {
        if proposed_discharge_w <= 0.0 || negative_export_triggered {
            return false;
        }
        if !period.ignore_cost_margin && !self.allow_auto_discharge(rates) {
            return false;
        }
        let any_near_full = batteries.iter().any(|b| {
            let max_limit = self
                .config
                .inverter
                .get(&b.name)
                .and_then(|cfg| cfg.max_charge_pct)
                .map(|p| p.min(98))
                .unwrap_or(95) as f64;
            let bms_full = self
                .inverters
                .get(&b.name)
                .and_then(|st| st.bms_max_charge_current)
                == Some(0.0);
            b.current_soc_pct >= max_limit || bms_full
        });
        pv_power >= 50.0 || any_near_full
    }

    fn is_negative_import_charge_active(
        &self,
        batteries: &[crate::battery_group::Battery],
        import_rate: f64,
    ) -> bool {
        if !import_rate.is_finite() || import_rate >= 0.0 {
            return false;
        }
        let tz_offset = get_timezone_offset(self.config.timezone.as_deref());
        let now = chrono::Utc::now().with_timezone(&tz_offset);
        let now_time = now.time();
        let in_demand_window = get_demand_window(Some(&self.config))
            .is_some_and(|(start, end)| is_time_in_window(now_time, start, end));
        let in_demand_period = self.config.period.iter().any(|(name, p)| {
            name.eq_ignore_ascii_case("demand")
                && parse_time(&p.start)
                    .zip(parse_time(&p.end))
                    .is_some_and(|(s, e)| is_time_in_window(now_time, s, e))
        });
        if in_demand_window || in_demand_period {
            return false;
        }
        batteries.iter().any(|b| {
            let max_limit = self
                .config
                .inverter
                .get(&b.name)
                .and_then(|cfg| cfg.max_charge_pct)
                .map(|p| p.min(98))
                .unwrap_or(95) as f64;
            let bms_full = self
                .inverters
                .get(&b.name)
                .and_then(|st| st.bms_max_charge_current)
                == Some(0.0);
            !bms_full && b.current_soc_pct < max_limit && b.current_soc_pct < b.max_soc_pct
        })
    }

    fn describe_decision(
        &self,
        period: &BatteryControlPeriod,
        is_high_price_discharge: bool,
        negative_export_triggered: bool,
        any_low_capacity: bool,
        neg_import_charge: bool,
    ) -> (&'static str, &'static str) {
        match self.mode {
            PowerManagerMode::ChargeBatteries => {
                ("charge_batteries", "Manual ChargeBatteries mode")
            }
            PowerManagerMode::MaximumFeedin => ("maximum_feedin", "Manual MaximumFeedin mode"),
            PowerManagerMode::Auto => {
                if is_high_price_discharge {
                    ("high_price_discharge", "High price discharge active")
                } else if period.force_discharge.is_some() {
                    ("force_discharge", "Period force discharge active")
                } else if neg_import_charge {
                    (
                        "negative_price_charge",
                        "Grid charging active (negative import price)",
                    )
                } else if period.grid_charge && any_low_capacity {
                    (
                        "grid_charge",
                        "Grid charging active (SoC below effective min)",
                    )
                } else if any_low_capacity && period.prefer_battery {
                    ("prefer_battery_charge", "Prefer battery charging active")
                } else if negative_export_triggered {
                    (
                        "discharge_blocked_negative_export",
                        "Auto discharge blocked by negative export",
                    )
                } else {
                    let rates = self.tariff_manager.get_current_rates();
                    if !period.ignore_cost_margin && !self.allow_auto_discharge(&rates) {
                        (
                            "discharge_blocked_cost",
                            "Auto discharge blocked by cycle/cost margin",
                        )
                    } else if period.grid_charge
                        && !any_low_capacity
                        && self.config.forecast_soc_enabled
                    {
                        (
                            "regulate_grid_target",
                            "Grid charge skipped: forecast-adjusted SoC satisfied",
                        )
                    } else {
                        ("regulate_grid_target", "Regulating grid target")
                    }
                }
            }
            PowerManagerMode::SmartHeuristic => ("smart_heuristic", "SmartHeuristic mode"),
            PowerManagerMode::EvolvedHeuristic => ("evolved_heuristic", "EvolvedHeuristic mode"),
            PowerManagerMode::MpcArbitrage => ("mpc_arbitrage", "MpcArbitrage mode"),
            PowerManagerMode::AdaptivePeakShaving => {
                ("adaptive_peak_shaving", "AdaptivePeakShaving mode")
            }
            PowerManagerMode::MpcOptimizer => ("mpc_optimizer", "MpcOptimizer mode"),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn record_decision_trace(
        &mut self,
        inverter_name: &str,
        action: &str,
        reason: &str,
        target_power_w: f64,
        pid_output_w: f64,
        effective_min_soc_pct: f64,
        solar_forecast_remaining_kwh: f64,
        forecast_adjusted_target_soc: Option<f64>,
    ) {
        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let commanded_power_w = self
            .commanded_powers
            .get(inverter_name)
            .copied()
            .unwrap_or(0) as f64;
        self.last_decision_trace = Some(crate::web_server::ControlDecisionTrace {
            timestamp,
            mode: self.mode.to_string(),
            action: action.to_string(),
            reason: reason.to_string(),
            target_power_w,
            commanded_power_w,
            pid_output_w,
            effective_min_soc_pct,
            solar_forecast_remaining_kwh,
            forecast_adjusted_target_soc,
            cycle_cost_cents: self.get_cycle_cost_cents(),
            battery_throughput_kwh: self.battery_throughput_kwh,
            estimated_wear_cost_cents: self.estimated_wear_cost_cents,
        });
    }

    pub fn evaluate_and_command(&mut self, inverter_name: &str) -> Option<i32> {
        if !self.inverters.contains_key(inverter_name) {
            self.inverters
                .insert(inverter_name.to_string(), InverterState::default());
        }

        let period_opt = self.get_period().cloned();
        if period_opt.is_none()
            && self.mode != PowerManagerMode::ChargeBatteries
            && self.mode != PowerManagerMode::MaximumFeedin
        {
            return None;
        }

        if !self.linked_batteries {
            let mut phase_sums = [0.0; 16];
            for (name, inv_cfg) in &self.config.inverter {
                if let Some(inv_state) = self.inverters.get(name) {
                    if let Some(sum) = phase_sums.get_mut(inv_cfg.phase) {
                        *sum += inv_state.discharge_power;
                    } else {
                        eprintln!(
                            "Phase {} out of bounds (max 15) for inverter {}",
                            inv_cfg.phase, name
                        );
                    }
                }
            }
            self.phase_discharge_power[..16].copy_from_slice(&phase_sums[..16]);
        }

        let min_charge = self
            .config
            .period
            .values()
            .map(|p| p.min_charge)
            .min()
            .unwrap_or(10);

        let default_period = BatteryControlPeriod {
            start: "00:00:00".to_string(),
            end: "23:59:59".to_string(),
            min_charge,
            grid_charge: false,
            force_discharge: None,
            grace: false,
            prefer_battery: false,
            min_charge_hysteresis: None,
            ignore_cost_margin: false,
        };
        let period = period_opt.unwrap_or(default_period);

        let amber = self.extract_amber_config();
        let AmberTariffParams {
            negative_export_prevent,
            low_price_charge,
            low_price_threshold,
            high_price_discharge,
            high_price_threshold,
            high_price_dynamic,
            high_price_reserve_soc,
            ..
        } = amber;

        let rates = self.tariff_manager.get_current_rates();
        let export_rate = rates.export_rate;

        let (sum_soc_wh, sum_wh) = self
            .config
            .inverter
            .iter()
            .filter(|(_, i)| i.has_battery())
            .fold((0.0, 0.0), |(s_soc, s_wh), (name, inv)| {
                let state = self.inverters.get(name).cloned().unwrap_or_default();
                let cap = inv.battery_capacity.unwrap_or(13.8) * 1000.0;
                (s_soc + (state.battery_capacity as f64) * cap, s_wh + cap)
            });
        let avg_soc_est = if sum_wh > 0.0 {
            sum_soc_wh / sum_wh
        } else {
            0.0
        };
        let total_capacity_kwh_est = sum_wh / 1000.0;

        let dynamic_threshold = if amber.high_price_dynamic {
            let res_soc = amber.high_price_reserve_soc.unwrap_or(50) as f64;
            let floor = amber
                .high_price_floor
                .unwrap_or(15.0)
                .max(self.get_cycle_cost_cents());
            let solar_cutoff_ts = self.calculate_next_solar_generation_start();
            let expected_load_kwh = self.get_expected_household_load_until(solar_cutoff_ts);
            let dump_soc_pct = (avg_soc_est - res_soc).max(0.0);
            let energy_above_reserve_kwh = (dump_soc_pct / 100.0) * total_capacity_kwh_est;
            let energy_to_dump_kwh =
                (energy_above_reserve_kwh - expected_load_kwh.max(0.0)).max(0.0);
            self.last_energy_to_dump_kwh = Some(energy_to_dump_kwh);
            self.last_expected_load_until_solar_kwh = Some(expected_load_kwh.max(0.0));
            self.last_forecast_peak_export = self
                .tariff_manager
                .get_forecast_peak_export(Some(solar_cutoff_ts));
            self.tariff_manager.update_dynamic_threshold(
                total_capacity_kwh_est,
                avg_soc_est,
                res_soc,
                self.max_total_discharge_power,
                floor,
                Some(solar_cutoff_ts),
                expected_load_kwh,
            )
        } else {
            self.last_energy_to_dump_kwh = None;
            self.last_expected_load_until_solar_kwh = None;
            self.last_forecast_peak_export = None;
            None
        };
        let (is_high_price_discharge, negative_export_triggered) =
            self.resolve_amber_discharge_flags(&amber, export_rate, dynamic_threshold);

        // Build list of Battery structs
        let mut battery_map = HashMap::new();
        for (name, inv_cfg) in &self.config.inverter {
            if !inv_cfg.has_battery() {
                continue;
            }
            let state = self.inverters.get(name).cloned().unwrap_or_default();
            let cap_kwh = inv_cfg
                .battery_capacity
                .filter(|&c| c > 0.0)
                .unwrap_or(13.8);
            let soc = state.battery_capacity as f64;
            let min_pct = if self.mode == PowerManagerMode::MaximumFeedin {
                inv_cfg.min_charge_pct.unwrap_or(10) as f64
            } else if is_high_price_discharge && self.mode == PowerManagerMode::Auto {
                let reserve = if high_price_dynamic || high_price_reserve_soc.is_some() {
                    high_price_reserve_soc.unwrap_or(50)
                } else {
                    inv_cfg.min_charge_pct.unwrap_or(10)
                };
                reserve.max(inv_cfg.min_charge_pct.unwrap_or(0)) as f64
            } else {
                period.min_charge.max(inv_cfg.min_charge_pct.unwrap_or(0)) as f64
            };
            let max_pct = inv_cfg.max_charge_pct.unwrap_or(95) as f64;

            let battery = crate::battery_group::Battery {
                name: name.clone(),
                capacity_wh: cap_kwh * 1000.0,
                current_soc_pct: soc,
                min_soc_pct: min_pct,
                max_soc_pct: max_pct,
                max_charge_power_w: inv_cfg.max_charge,
                max_discharge_power_w: inv_cfg.max_discharge,
            };
            battery_map.insert(name.clone(), battery);
        }

        let now_inst = std::time::Instant::now();
        let dt_sec = now_inst
            .duration_since(self.last_regulation_update)
            .as_secs_f64();
        if (1.0..300.0).contains(&dt_sec) {
            let dt_hours = dt_sec / 3600.0;
            let rates = self.tariff_manager.get_current_rates();
            self.update_battery_energy_tracking(dt_hours, &rates);
        }

        let unique_phases: std::collections::HashSet<usize> =
            self.config.inverter.values().map(|inv| inv.phase).collect();
        let phase_count = unique_phases.len().max(1) as f64;

        if self.linked_batteries {
            let batteries_list: Vec<crate::battery_group::Battery> =
                battery_map.values().cloned().collect();
            let mut global_group = crate::battery_group::BatteryGroup::new(batteries_list);

            let max_total_charge = self.max_total_charge_power;
            let max_total_discharge = self.max_total_discharge_power;
            let total_pv: f64 = self
                .inverters
                .values()
                .map(|inv| inv.pv1_power + inv.pv2_power)
                .sum();
            let avg_soc = if !global_group.batteries.is_empty() {
                global_group
                    .batteries
                    .iter()
                    .map(|b| b.current_soc_pct * b.capacity_wh)
                    .sum::<f64>()
                    / global_group
                        .batteries
                        .iter()
                        .map(|b| b.capacity_wh)
                        .sum::<f64>()
            } else {
                0.0
            };
            let total_capacity_kwh = global_group
                .batteries
                .iter()
                .map(|b| b.capacity_wh)
                .sum::<f64>()
                / 1000.0;

            let base_min_soc = period.min_charge as f64;
            let hard_min_soc = global_group
                .batteries
                .iter()
                .filter_map(|b| self.config.inverter.get(&b.name))
                .map(|inv| inv.min_charge_pct.unwrap_or(10) as f64)
                .fold(0.0_f64, f64::max);
            let (effective_min_soc, remaining_solar_kwh, forecast_adjusted_target_soc) = self
                .calculate_forecast_adjusted_min_soc(
                    base_min_soc,
                    hard_min_soc,
                    total_capacity_kwh,
                );
            if self.mode == PowerManagerMode::Auto
                && period.grid_charge
                && self.config.forecast_soc_enabled
            {
                for b in &mut global_group.batteries {
                    let inv_min = self
                        .config
                        .inverter
                        .get(&b.name)
                        .and_then(|inv| inv.min_charge_pct)
                        .unwrap_or(0) as f64;
                    b.min_soc_pct = effective_min_soc.max(inv_min);
                }
            }

            let any_low_capacity = self.check_low_capacity(&global_group.batteries, &period);
            let import_rate = self.tariff_manager.get_current_rates().import_rate;
            let neg_import_charge =
                self.is_negative_import_charge_active(&global_group.batteries, import_rate);

            let current_period_key = format!("{}-{}", period.start, period.end);
            if self.last_mode != Some(self.mode)
                || self.last_period_name.as_ref() != Some(&current_period_key)
            {
                self.total_discharge_power = 0.0;
                self.last_mode = Some(self.mode);
                self.last_period_name = Some(current_period_key);
            }

            let target_power = match self.mode {
                PowerManagerMode::ChargeBatteries => {
                    self.total_discharge_power = 0.0;
                    -max_total_charge
                }
                PowerManagerMode::MaximumFeedin => {
                    self.total_discharge_power = 0.0;
                    max_total_discharge
                }
                PowerManagerMode::Auto => {
                    if is_high_price_discharge {
                        self.total_discharge_power = 0.0;
                        if global_group
                            .batteries
                            .iter()
                            .any(|b| b.current_soc_pct > b.min_soc_pct)
                        {
                            max_total_discharge
                        } else {
                            0.0
                        }
                    } else if let Some(fd_w) = period.force_discharge {
                        self.total_discharge_power = 0.0;
                        if global_group
                            .batteries
                            .iter()
                            .any(|b| b.current_soc_pct > b.min_soc_pct)
                        {
                            fd_w.min(max_total_discharge)
                        } else {
                            let total_error = self.total_power - self.grid_target;
                            let now = std::time::Instant::now();
                            if now
                                .duration_since(self.last_regulation_update)
                                .as_secs_f64()
                                >= 1.0
                            {
                                self.total_discharge_power += total_error;
                            }
                            self.total_discharge_power = self
                                .total_discharge_power
                                .clamp(-max_total_charge, max_total_discharge);
                            self.total_discharge_power
                        }
                    } else if neg_import_charge || (period.grid_charge && any_low_capacity) {
                        self.total_discharge_power = 0.0;
                        -max_total_charge
                    } else if any_low_capacity && period.prefer_battery {
                        self.total_discharge_power = 0.0;
                        (-total_pv).max(-max_total_charge)
                    } else {
                        let any_battery_discharging =
                            self.inverters.values().any(|inv| inv.battery_power > 50.0);
                        let min_discharge = if any_battery_discharging
                            || self
                                .last_high_price_discharge_end
                                .is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(15))
                        {
                            0.0
                        } else {
                            -max_total_charge
                        };
                        self.regulate_grid_target(min_discharge, max_total_discharge);

                        let rates = self.tariff_manager.get_current_rates();
                        if negative_export_triggered
                            || (!period.ignore_cost_margin && !self.allow_auto_discharge(&rates))
                        {
                            self.total_discharge_power = self.total_discharge_power.min(0.0);
                        } else if self.should_handoff_to_self_use(
                            &global_group.batteries,
                            total_pv,
                            self.total_discharge_power,
                            negative_export_triggered,
                            &period,
                            &rates,
                        ) {
                            // Drop to native Self-Use (command_power = 0) so SolaX G3 MPPT
                            // never gets trapped throttling solar when covering load or near full SoC.
                            self.total_discharge_power = 0.0;
                        }
                        self.total_discharge_power
                    }
                }
                PowerManagerMode::SmartHeuristic => {
                    let rates = self.tariff_manager.get_current_rates();
                    let import_rate = rates.import_rate;
                    let export_rate = rates.export_rate;

                    let tz_offset = get_timezone_offset(self.config.timezone.as_deref());
                    let now = chrono::Utc::now().with_timezone(&tz_offset);
                    let now_time = now.time();
                    let demand_window = get_demand_window(Some(&self.config));

                    let reserve_kwh = if demand_window.is_some_and(|(start, end)| {
                        is_time_in_window(now_time, start - chrono::Duration::hours(3), end)
                    }) {
                        5.0
                    } else {
                        2.0
                    };
                    let reserve_pct = ((reserve_kwh / total_capacity_kwh.max(1.0)) * 100.0) as u8;
                    let reserve_pct = reserve_pct.max(period.min_charge);

                    let negative_export_triggered = negative_export_prevent && export_rate < 0.0;

                    if import_rate < 0.0 || negative_export_triggered {
                        let group_max_charge_pct = global_group
                            .batteries
                            .iter()
                            .map(|b| b.max_soc_pct)
                            .fold(0.0_f64, |a, b| a.max(b));
                        if avg_soc < group_max_charge_pct {
                            -max_total_charge
                        } else {
                            0.0
                        }
                    } else if high_price_discharge
                        && export_rate >= high_price_threshold
                        && avg_soc > reserve_pct as f64
                    {
                        max_total_discharge
                    } else if demand_window
                        .is_some_and(|(start, _)| now_time.hour() >= 10 && now_time < start)
                        && (low_price_charge && import_rate <= low_price_threshold
                            || self.config.demand.as_ref().map_or(0.0, |d| d.rate) > 0.0)
                        && avg_soc < 85.0
                    {
                        -max_total_charge
                    } else {
                        let total_error = self.total_power - self.grid_target;
                        let now = std::time::Instant::now();
                        if now
                            .duration_since(self.last_regulation_update)
                            .as_secs_f64()
                            >= 1.0
                        {
                            self.total_discharge_power += total_error * 0.1;
                        }
                        self.total_discharge_power = self
                            .total_discharge_power
                            .clamp(-max_total_charge, max_total_discharge);
                        self.total_discharge_power
                    }
                }
                PowerManagerMode::EvolvedHeuristic => {
                    let rates = self.tariff_manager.get_current_rates();
                    let import_rate = rates.import_rate;
                    let export_rate = rates.export_rate;

                    let tz_offset = get_timezone_offset(self.config.timezone.as_deref());
                    let now = chrono::Utc::now().with_timezone(&tz_offset);
                    let now_time = now.time();
                    let hour = now.hour();
                    let demand_window = get_demand_window(Some(&self.config));

                    let month_key = chrono::Datelike::month(&now).to_string();
                    let eh_config = self
                        .config
                        .evolved_heuristic_monthly
                        .as_ref()
                        .and_then(|m| m.get(&month_key).cloned())
                        .or_else(|| self.config.evolved_heuristic.clone())
                        .unwrap_or_default();

                    if import_rate < eh_config.neg_price_threshold {
                        let group_max_charge_pct = global_group
                            .batteries
                            .iter()
                            .map(|b| b.max_soc_pct)
                            .fold(0.0_f64, |a, b| a.max(b));
                        if avg_soc < group_max_charge_pct {
                            -max_total_charge
                        } else {
                            0.0
                        }
                    } else if export_rate >= eh_config.tier2_export_dump_threshold
                        || export_rate >= eh_config.export_dump_threshold
                    {
                        let is_near_or_in_demand = if let Some((_, end)) = demand_window {
                            let hour_val = hour as i32;
                            let end_hour = end.hour() as i32;
                            hour_val >= 12 && hour_val < end_hour
                        } else {
                            (12..21).contains(&hour)
                        };
                        let reserve_kwh = if export_rate >= eh_config.tier2_export_dump_threshold {
                            eh_config.tier2_dump_reserve
                        } else if is_near_or_in_demand {
                            eh_config.dump_reserve_demand
                        } else {
                            eh_config.dump_reserve_normal
                        };
                        let reserve_pct =
                            ((reserve_kwh / total_capacity_kwh.max(1.0)) * 100.0).clamp(0.0, 100.0);

                        if avg_soc > reserve_pct {
                            max_total_discharge
                        } else {
                            0.0
                        }
                    } else if self.should_evolved_pre_charge(
                        demand_window,
                        hour,
                        &eh_config,
                        import_rate,
                        avg_soc,
                    ) {
                        -max_total_charge
                    } else if demand_window
                        .is_some_and(|(start, end)| is_time_in_window(now_time, start, end))
                    {
                        let orig_target = self.grid_target;
                        if eh_config.use_adaptive_shaving {
                            let monthly_peak = self.get_monthly_peak_draw();
                            self.grid_target =
                                (monthly_peak - eh_config.adaptive_safety_buffer).max(0.0);
                        } else {
                            self.grid_target = 0.0;
                        }

                        let total_error = self.total_power - self.grid_target;
                        let now = std::time::Instant::now();
                        if now
                            .duration_since(self.last_regulation_update)
                            .as_secs_f64()
                            >= 1.0
                        {
                            self.total_discharge_power += total_error * 0.1;
                        }
                        self.total_discharge_power = self
                            .total_discharge_power
                            .clamp(-max_total_charge, max_total_discharge);

                        self.grid_target = orig_target;
                        self.total_discharge_power
                    } else {
                        let total_error = self.total_power - self.grid_target;
                        let now = std::time::Instant::now();
                        if now
                            .duration_since(self.last_regulation_update)
                            .as_secs_f64()
                            >= 1.0
                        {
                            self.total_discharge_power += total_error * 0.1;
                        }
                        self.total_discharge_power = self
                            .total_discharge_power
                            .clamp(-max_total_charge, max_total_discharge);
                        self.total_discharge_power
                    }
                }
                PowerManagerMode::AdaptivePeakShaving => {
                    let rates = self.tariff_manager.get_current_rates();
                    let import_rate = rates.import_rate;
                    let export_rate = rates.export_rate;

                    let tz_offset = get_timezone_offset(self.config.timezone.as_deref());
                    let now = chrono::Utc::now().with_timezone(&tz_offset);
                    let now_time = now.time();
                    let demand_window = get_demand_window(Some(&self.config));

                    let reserve_kwh = if demand_window.is_some_and(|(start, end)| {
                        is_time_in_window(now_time, start - chrono::Duration::hours(3), end)
                    }) {
                        5.0
                    } else {
                        2.0
                    };
                    let reserve_pct = ((reserve_kwh / total_capacity_kwh.max(1.0)) * 100.0) as u8;
                    let reserve_pct = reserve_pct.max(period.min_charge);

                    let negative_export_triggered = negative_export_prevent && export_rate < 0.0;

                    if import_rate < 0.0 || negative_export_triggered {
                        let group_max_charge_pct = global_group
                            .batteries
                            .iter()
                            .map(|b| b.max_soc_pct)
                            .fold(0.0_f64, |a, b| a.max(b));
                        if avg_soc < group_max_charge_pct {
                            -max_total_charge
                        } else {
                            0.0
                        }
                    } else if high_price_discharge
                        && export_rate >= high_price_threshold
                        && avg_soc > (reserve_pct + 10) as f64
                    {
                        max_total_discharge
                    } else if demand_window
                        .is_some_and(|(start, _)| now_time.hour() >= 10 && now_time < start)
                        && (low_price_charge && import_rate <= low_price_threshold
                            || self.config.demand.as_ref().map_or(0.0, |d| d.rate) > 0.0)
                        && avg_soc < 85.0
                    {
                        -max_total_charge
                    } else if demand_window
                        .is_some_and(|(start, end)| is_time_in_window(now_time, start, end))
                    {
                        let monthly_peak = self.get_monthly_peak_draw();
                        let orig_target = self.grid_target;
                        self.grid_target = monthly_peak;

                        let total_error = self.total_power - self.grid_target;
                        let now = std::time::Instant::now();
                        if now
                            .duration_since(self.last_regulation_update)
                            .as_secs_f64()
                            >= 1.0
                        {
                            self.total_discharge_power += total_error * 0.1;
                        }
                        self.total_discharge_power = self
                            .total_discharge_power
                            .clamp(-max_total_charge, max_total_discharge);

                        self.grid_target = orig_target;
                        self.total_discharge_power
                    } else {
                        let total_error = self.total_power - self.grid_target;
                        let now = std::time::Instant::now();
                        if now
                            .duration_since(self.last_regulation_update)
                            .as_secs_f64()
                            >= 1.0
                        {
                            self.total_discharge_power += total_error * 0.1;
                        }
                        self.total_discharge_power = self
                            .total_discharge_power
                            .clamp(-max_total_charge, max_total_discharge);
                        self.total_discharge_power
                    }
                }
                PowerManagerMode::MpcOptimizer => {
                    let rates = self.tariff_manager.get_current_rates();
                    let import_rate = rates.import_rate;
                    let export_rate = rates.export_rate;

                    let tz_offset = get_timezone_offset(self.config.timezone.as_deref());
                    let now = chrono::Utc::now().with_timezone(&tz_offset);
                    let now_time = now.time();
                    let demand_window = get_demand_window(Some(&self.config));

                    let (expected_solar, demand_needed, cheap_threshold, _, _) =
                        self.get_persistence_metrics();

                    let required_reserve = demand_needed.min(total_capacity_kwh * 0.95);
                    let reserve_pct =
                        ((required_reserve / total_capacity_kwh.max(1.0)) * 100.0) as u8;
                    let reserve_pct = reserve_pct.max(period.min_charge);

                    let negative_export_triggered = negative_export_prevent && export_rate < 0.0;

                    if import_rate < 0.0 || negative_export_triggered {
                        let group_max_charge_pct = global_group
                            .batteries
                            .iter()
                            .map(|b| b.max_soc_pct)
                            .fold(0.0_f64, |a, b| a.max(b));
                        if avg_soc < group_max_charge_pct {
                            -max_total_charge
                        } else {
                            0.0
                        }
                    } else if high_price_discharge
                        && export_rate >= high_price_threshold
                        && avg_soc > (reserve_pct + 10) as f64
                    {
                        max_total_discharge
                    } else if demand_window.is_some_and(|(start, _)| now_time < start)
                        && ((avg_soc / 100.0 * total_capacity_kwh) + expected_solar)
                            < required_reserve
                    {
                        let is_cheap = if low_price_charge {
                            import_rate <= low_price_threshold
                        } else {
                            import_rate < 12.0 || import_rate <= cheap_threshold
                        } || self.config.demand.as_ref().map_or(0.0, |d| d.rate)
                            > 0.0;
                        if is_cheap {
                            -max_total_charge
                        } else {
                            let total_error = self.total_power - self.grid_target;
                            let now = std::time::Instant::now();
                            if now
                                .duration_since(self.last_regulation_update)
                                .as_secs_f64()
                                >= 1.0
                            {
                                self.total_discharge_power += total_error * 0.1;
                            }
                            self.total_discharge_power = self
                                .total_discharge_power
                                .clamp(-max_total_charge, max_total_discharge);
                            self.total_discharge_power
                        }
                    } else {
                        let total_error = self.total_power - self.grid_target;
                        let now = std::time::Instant::now();
                        if now
                            .duration_since(self.last_regulation_update)
                            .as_secs_f64()
                            >= 1.0
                        {
                            self.total_discharge_power += total_error * 0.1;
                        }
                        self.total_discharge_power = self
                            .total_discharge_power
                            .clamp(-max_total_charge, max_total_discharge);
                        self.total_discharge_power
                    }
                }
                PowerManagerMode::MpcArbitrage => {
                    let rates = self.tariff_manager.get_current_rates();
                    let import_rate = rates.import_rate;
                    let export_rate = rates.export_rate;

                    let tz_offset = get_timezone_offset(self.config.timezone.as_deref());
                    let now = chrono::Utc::now().with_timezone(&tz_offset);
                    let now_time = now.time();
                    let demand_window = get_demand_window(Some(&self.config));

                    let (
                        expected_solar,
                        demand_needed,
                        cheap_threshold,
                        night_needed,
                        night_avg_price,
                    ) = self.get_persistence_metrics();

                    let demand_reserve = demand_needed.min(total_capacity_kwh * 0.95);
                    let total_needed = demand_needed + night_needed;
                    let required_reserve = total_needed.min(total_capacity_kwh * 0.95);

                    let current_charge = (avg_soc / 100.0) * total_capacity_kwh;
                    let is_cheap = if low_price_charge {
                        import_rate <= low_price_threshold
                    } else {
                        import_rate < 12.0 || import_rate <= cheap_threshold
                    } || self.config.demand.as_ref().map_or(0.0, |d| d.rate) > 0.0;
                    let now_before_demand = demand_window.is_none_or(|(start, _)| now_time < start);

                    let target_reserve = if night_avg_price > import_rate * 1.10 {
                        required_reserve
                    } else {
                        demand_reserve
                    };
                    let reserve_pct =
                        ((target_reserve / total_capacity_kwh.max(1.0)) * 100.0) as u8;
                    let reserve_pct = reserve_pct.max(period.min_charge);

                    let negative_export_triggered = negative_export_prevent && export_rate < 0.0;

                    if import_rate < 0.0 || negative_export_triggered {
                        let group_max_charge_pct = global_group
                            .batteries
                            .iter()
                            .map(|b| b.max_soc_pct)
                            .fold(0.0_f64, |a, b| a.max(b));
                        if avg_soc < group_max_charge_pct {
                            -max_total_charge
                        } else {
                            0.0
                        }
                    } else if high_price_discharge
                        && export_rate >= high_price_threshold
                        && avg_soc > (reserve_pct + 10) as f64
                    {
                        max_total_discharge
                    } else if now_before_demand
                        && (current_charge + expected_solar) < target_reserve
                        && is_cheap
                    {
                        -max_total_charge
                    } else {
                        let total_error = self.total_power - self.grid_target;
                        let now = std::time::Instant::now();
                        if now
                            .duration_since(self.last_regulation_update)
                            .as_secs_f64()
                            >= 1.0
                        {
                            self.total_discharge_power += total_error * 0.1;
                        }
                        self.total_discharge_power = self
                            .total_discharge_power
                            .clamp(-max_total_charge, max_total_discharge);
                        self.total_discharge_power
                    }
                }
            };

            let num_inverters = self.config_inverters_count as f64;
            global_group.calculate_and_constrain(
                target_power,
                &self.config.inverter,
                &mut self.inverters,
                &mut self.assist_needed,
                &mut self.commanded_powers,
                self.mode,
                &period,
                num_inverters,
                negative_export_triggered,
            );

            let (action, reason) = self.describe_decision(
                &period,
                is_high_price_discharge,
                negative_export_triggered,
                any_low_capacity,
                neg_import_charge,
            );
            self.record_decision_trace(
                inverter_name,
                action,
                reason,
                target_power,
                self.total_discharge_power,
                effective_min_soc,
                remaining_solar_kwh,
                forecast_adjusted_target_soc,
            );

            let now = std::time::Instant::now();
            if now
                .duration_since(self.last_regulation_update)
                .as_secs_f64()
                >= 1.0
            {
                self.last_regulation_update = now;
            }
        } else {
            // Group by phase
            let mut phase_inverters: HashMap<usize, Vec<String>> = HashMap::new();
            for (name, inv_cfg) in &self.config.inverter {
                phase_inverters
                    .entry(inv_cfg.phase)
                    .or_default()
                    .push(name.clone());
            }

            let mut total_target_power = 0.0;
            let mut trace_action = "";
            let mut trace_reason = "";
            let mut trace_effective_min_soc = period.min_charge as f64;
            let mut trace_remaining_solar_kwh = 0.0;
            let mut trace_forecast_adjusted_target_soc = None;
            let mut trace_set = false;

            for (&p, name_list) in &phase_inverters {
                if p >= 16 {
                    eprintln!("Phase {} out of bounds (max 15), skipping", p);
                    continue;
                }
                let batteries_list: Vec<crate::battery_group::Battery> = name_list
                    .iter()
                    .filter_map(|n| battery_map.get(n).cloned())
                    .collect();
                let mut phase_group = crate::battery_group::BatteryGroup::new(batteries_list);

                let max_phase_charge: f64 = name_list
                    .iter()
                    .filter_map(|n| self.config.inverter.get(n))
                    .map(|i| i.max_charge)
                    .sum();
                let max_phase_discharge: f64 = name_list
                    .iter()
                    .filter_map(|n| self.config.inverter.get(n))
                    .map(|i| i.max_discharge)
                    .sum();
                let phase_pv: f64 = name_list
                    .iter()
                    .filter_map(|n| self.inverters.get(n))
                    .map(|inv| inv.pv1_power + inv.pv2_power)
                    .sum();
                let avg_soc = if !phase_group.batteries.is_empty() {
                    phase_group
                        .batteries
                        .iter()
                        .map(|b| b.current_soc_pct * b.capacity_wh)
                        .sum::<f64>()
                        / phase_group
                            .batteries
                            .iter()
                            .map(|b| b.capacity_wh)
                            .sum::<f64>()
                } else {
                    0.0
                };
                let total_capacity_kwh = phase_group
                    .batteries
                    .iter()
                    .map(|b| b.capacity_wh)
                    .sum::<f64>()
                    / 1000.0;

                let base_min_soc = period.min_charge as f64;
                let hard_min_soc = phase_group
                    .batteries
                    .iter()
                    .filter_map(|b| self.config.inverter.get(&b.name))
                    .map(|inv| inv.min_charge_pct.unwrap_or(10) as f64)
                    .fold(0.0_f64, f64::max);
                let (effective_min_soc, remaining_solar_kwh, forecast_adjusted_target_soc) = self
                    .calculate_forecast_adjusted_min_soc(
                        base_min_soc,
                        hard_min_soc,
                        total_capacity_kwh,
                    );
                if self.mode == PowerManagerMode::Auto
                    && period.grid_charge
                    && self.config.forecast_soc_enabled
                {
                    for b in &mut phase_group.batteries {
                        let inv_min = self
                            .config
                            .inverter
                            .get(&b.name)
                            .and_then(|inv| inv.min_charge_pct)
                            .unwrap_or(0) as f64;
                        b.min_soc_pct = effective_min_soc.max(inv_min);
                    }
                }

                let any_low_capacity = self.check_low_capacity(&phase_group.batteries, &period);
                let import_rate = self.tariff_manager.get_current_rates().import_rate;
                let neg_import_charge =
                    self.is_negative_import_charge_active(&phase_group.batteries, import_rate);

                let use_total = name_list.iter().any(|n| {
                    self.config
                        .inverter
                        .get(n)
                        .is_some_and(|cfg| cfg.use_total_power)
                });
                let phase_error = if use_total {
                    self.total_power - self.grid_target
                } else {
                    self.phase_power[p] - (self.grid_target / phase_count)
                };

                let target_power = match self.mode {
                    PowerManagerMode::ChargeBatteries => -max_phase_charge,
                    PowerManagerMode::MaximumFeedin => max_phase_discharge,
                    PowerManagerMode::Auto => {
                        if is_high_price_discharge {
                            self.phase_discharge_power[p] = 0.0;
                            if phase_group
                                .batteries
                                .iter()
                                .any(|b| b.current_soc_pct > b.min_soc_pct)
                            {
                                max_phase_discharge
                            } else {
                                0.0
                            }
                        } else if let Some(fd_w) = period.force_discharge {
                            self.phase_discharge_power[p] = 0.0;
                            if phase_group
                                .batteries
                                .iter()
                                .any(|b| b.current_soc_pct > b.min_soc_pct)
                            {
                                (fd_w / phase_count).min(max_phase_discharge)
                            } else {
                                let now = std::time::Instant::now();
                                if now
                                    .duration_since(self.last_regulation_update)
                                    .as_secs_f64()
                                    >= 1.0
                                {
                                    self.phase_discharge_power[p] += phase_error * 0.25;
                                }
                                self.phase_discharge_power[p] = self.phase_discharge_power[p]
                                    .clamp(-max_phase_charge, max_phase_discharge);
                                self.phase_discharge_power[p]
                            }
                        } else {
                            let now = std::time::Instant::now();
                            if now
                                .duration_since(self.last_regulation_update)
                                .as_secs_f64()
                                >= 1.0
                            {
                                self.phase_discharge_power[p] += phase_error * 0.25;
                            }
                            self.phase_discharge_power[p] = self.phase_discharge_power[p]
                                .clamp(-max_phase_charge, max_phase_discharge);

                            let rates = self.tariff_manager.get_current_rates();
                            if negative_export_triggered
                                || (!period.ignore_cost_margin
                                    && !self.allow_auto_discharge(&rates))
                            {
                                self.phase_discharge_power[p] =
                                    self.phase_discharge_power[p].min(0.0);
                            } else if self.should_handoff_to_self_use(
                                &phase_group.batteries,
                                phase_pv,
                                self.phase_discharge_power[p],
                                negative_export_triggered,
                                &period,
                                &rates,
                            ) {
                                self.phase_discharge_power[p] = 0.0;
                            }

                            if neg_import_charge || (period.grid_charge && any_low_capacity) {
                                -max_phase_charge
                            } else if any_low_capacity && period.prefer_battery {
                                (-phase_pv).max(-max_phase_charge)
                            } else {
                                self.phase_discharge_power[p]
                            }
                        }
                    }
                    PowerManagerMode::SmartHeuristic => {
                        let rates = self.tariff_manager.get_current_rates();
                        let import_rate = rates.import_rate;
                        let export_rate = rates.export_rate;

                        let tz_offset = get_timezone_offset(self.config.timezone.as_deref());
                        let now = chrono::Utc::now().with_timezone(&tz_offset);
                        let now_time = now.time();
                        let demand_window = get_demand_window(Some(&self.config));

                        let reserve_kwh = if demand_window.is_some_and(|(start, end)| {
                            is_time_in_window(now_time, start - chrono::Duration::hours(3), end)
                        }) {
                            5.0
                        } else {
                            2.0
                        };
                        let reserve_pct =
                            ((reserve_kwh / total_capacity_kwh.max(1.0)) * 100.0) as u8;
                        let reserve_pct = reserve_pct.max(period.min_charge);

                        let negative_export_prevent =
                            if let Some(crate::config::TariffConfig::Amber {
                                negative_export_prevent,
                                ..
                            }) = self.tariff_manager.config()
                            {
                                *negative_export_prevent
                            } else {
                                false
                            };
                        let low_price_charge = if let Some(crate::config::TariffConfig::Amber {
                            low_price_charge,
                            ..
                        }) = self.tariff_manager.config()
                        {
                            *low_price_charge
                        } else {
                            false
                        };
                        let low_price_threshold =
                            if let Some(crate::config::TariffConfig::Amber {
                                low_price_threshold,
                                ..
                            }) = self.tariff_manager.config()
                            {
                                *low_price_threshold
                            } else {
                                15.0
                            };
                        let high_price_discharge =
                            if let Some(crate::config::TariffConfig::Amber {
                                high_price_discharge,
                                ..
                            }) = self.tariff_manager.config()
                            {
                                *high_price_discharge
                            } else {
                                false
                            };
                        let high_price_threshold =
                            if let Some(crate::config::TariffConfig::Amber {
                                high_price_threshold,
                                ..
                            }) = self.tariff_manager.config()
                            {
                                *high_price_threshold
                            } else {
                                30.0
                            };

                        let negative_export_triggered =
                            negative_export_prevent && export_rate < 0.0;

                        if import_rate < 0.0 || negative_export_triggered {
                            let group_max_charge_pct = phase_group
                                .batteries
                                .iter()
                                .map(|b| b.max_soc_pct)
                                .fold(0.0_f64, |a, b| a.max(b));
                            if avg_soc < group_max_charge_pct {
                                -max_phase_charge
                            } else {
                                0.0
                            }
                        } else if high_price_discharge
                            && export_rate >= high_price_threshold
                            && avg_soc > reserve_pct as f64
                        {
                            max_phase_discharge
                        } else if demand_window
                            .is_some_and(|(start, _)| now_time.hour() >= 10 && now_time < start)
                            && (low_price_charge && import_rate <= low_price_threshold
                                || self.config.demand.as_ref().map_or(0.0, |d| d.rate) > 0.0)
                            && avg_soc < 85.0
                        {
                            -max_phase_charge
                        } else {
                            let now = std::time::Instant::now();
                            if now
                                .duration_since(self.last_regulation_update)
                                .as_secs_f64()
                                >= 1.0
                            {
                                self.phase_discharge_power[p] += phase_error * 0.25;
                            }
                            self.phase_discharge_power[p] = self.phase_discharge_power[p]
                                .clamp(-max_phase_charge, max_phase_discharge);
                            self.phase_discharge_power[p]
                        }
                    }
                    PowerManagerMode::EvolvedHeuristic => {
                        let rates = self.tariff_manager.get_current_rates();
                        let import_rate = rates.import_rate;
                        let export_rate = rates.export_rate;

                        let tz_offset = get_timezone_offset(self.config.timezone.as_deref());
                        let now = chrono::Utc::now().with_timezone(&tz_offset);
                        let now_time = now.time();
                        let hour = now.hour();
                        let demand_window = get_demand_window(Some(&self.config));

                        let month_key = chrono::Datelike::month(&now).to_string();
                        let eh_config = self
                            .config
                            .evolved_heuristic_monthly
                            .as_ref()
                            .and_then(|m| m.get(&month_key).cloned())
                            .or_else(|| self.config.evolved_heuristic.clone())
                            .unwrap_or_default();

                        if import_rate < eh_config.neg_price_threshold {
                            let group_max_charge_pct = phase_group
                                .batteries
                                .iter()
                                .map(|b| b.max_soc_pct)
                                .fold(0.0_f64, |a, b| a.max(b));
                            if avg_soc < group_max_charge_pct {
                                -max_phase_charge
                            } else {
                                0.0
                            }
                        } else if export_rate >= eh_config.tier2_export_dump_threshold
                            || export_rate >= eh_config.export_dump_threshold
                        {
                            let is_near_or_in_demand = if let Some((_, end)) = demand_window {
                                let hour_val = hour as i32;
                                let end_hour = end.hour() as i32;
                                hour_val >= 12 && hour_val < end_hour
                            } else {
                                (12..21).contains(&hour)
                            };
                            let reserve_kwh =
                                if export_rate >= eh_config.tier2_export_dump_threshold {
                                    eh_config.tier2_dump_reserve
                                } else if is_near_or_in_demand {
                                    eh_config.dump_reserve_demand
                                } else {
                                    eh_config.dump_reserve_normal
                                };
                            let reserve_pct = ((reserve_kwh / total_capacity_kwh.max(1.0)) * 100.0)
                                .clamp(0.0, 100.0);

                            if avg_soc > reserve_pct {
                                max_phase_discharge
                            } else {
                                0.0
                            }
                        } else if self.should_evolved_pre_charge(
                            demand_window,
                            hour,
                            &eh_config,
                            import_rate,
                            avg_soc,
                        ) {
                            -max_phase_charge
                        } else if demand_window
                            .is_some_and(|(start, end)| is_time_in_window(now_time, start, end))
                        {
                            let effective_target = if eh_config.use_adaptive_shaving {
                                let monthly_peak = self.get_monthly_peak_draw();
                                (monthly_peak - eh_config.adaptive_safety_buffer).max(0.0)
                            } else {
                                0.0
                            };
                            let phase_error = if use_total {
                                self.total_power - effective_target
                            } else {
                                self.phase_power[p] - (effective_target / phase_count)
                            };

                            let now = std::time::Instant::now();
                            if now
                                .duration_since(self.last_regulation_update)
                                .as_secs_f64()
                                >= 1.0
                            {
                                self.phase_discharge_power[p] += phase_error * 0.25;
                            }
                            self.phase_discharge_power[p] = self.phase_discharge_power[p]
                                .clamp(-max_phase_charge, max_phase_discharge);

                            self.phase_discharge_power[p]
                        } else {
                            let now = std::time::Instant::now();
                            if now
                                .duration_since(self.last_regulation_update)
                                .as_secs_f64()
                                >= 1.0
                            {
                                self.phase_discharge_power[p] += phase_error * 0.25;
                            }
                            self.phase_discharge_power[p] = self.phase_discharge_power[p]
                                .clamp(-max_phase_charge, max_phase_discharge);
                            self.phase_discharge_power[p]
                        }
                    }
                    PowerManagerMode::AdaptivePeakShaving => {
                        let rates = self.tariff_manager.get_current_rates();
                        let import_rate = rates.import_rate;
                        let export_rate = rates.export_rate;

                        let tz_offset = get_timezone_offset(self.config.timezone.as_deref());
                        let now = chrono::Utc::now().with_timezone(&tz_offset);
                        let now_time = now.time();
                        let demand_window = get_demand_window(Some(&self.config));

                        let reserve_kwh = if demand_window.is_some_and(|(start, end)| {
                            is_time_in_window(now_time, start - chrono::Duration::hours(3), end)
                        }) {
                            5.0
                        } else {
                            2.0
                        };
                        let reserve_pct =
                            ((reserve_kwh / total_capacity_kwh.max(1.0)) * 100.0) as u8;
                        let reserve_pct = reserve_pct.max(period.min_charge);

                        let negative_export_prevent =
                            if let Some(crate::config::TariffConfig::Amber {
                                negative_export_prevent,
                                ..
                            }) = self.tariff_manager.config()
                            {
                                *negative_export_prevent
                            } else {
                                false
                            };
                        let high_price_discharge =
                            if let Some(crate::config::TariffConfig::Amber {
                                high_price_discharge,
                                ..
                            }) = self.tariff_manager.config()
                            {
                                *high_price_discharge
                            } else {
                                false
                            };
                        let high_price_threshold =
                            if let Some(crate::config::TariffConfig::Amber {
                                high_price_threshold,
                                ..
                            }) = self.tariff_manager.config()
                            {
                                *high_price_threshold
                            } else {
                                30.0
                            };

                        let negative_export_triggered =
                            negative_export_prevent && export_rate < 0.0;

                        if import_rate < 0.0 || negative_export_triggered {
                            let group_max_charge_pct = phase_group
                                .batteries
                                .iter()
                                .map(|b| b.max_soc_pct)
                                .fold(0.0_f64, |a, b| a.max(b));
                            if avg_soc < group_max_charge_pct {
                                -max_phase_charge
                            } else {
                                0.0
                            }
                        } else if high_price_discharge
                            && export_rate >= high_price_threshold
                            && avg_soc > (reserve_pct + 10) as f64
                        {
                            max_phase_discharge
                        } else if demand_window
                            .is_some_and(|(start, _)| now_time.hour() >= 10 && now_time < start)
                            && (low_price_charge && import_rate <= low_price_threshold
                                || self.config.demand.as_ref().map_or(0.0, |d| d.rate) > 0.0)
                            && avg_soc < 85.0
                        {
                            -max_phase_charge
                        } else if demand_window
                            .is_some_and(|(start, end)| is_time_in_window(now_time, start, end))
                        {
                            let monthly_peak = self.get_monthly_peak_draw();
                            let phase_error = if use_total {
                                self.total_power - monthly_peak
                            } else {
                                self.phase_power[p] - (monthly_peak / phase_count)
                            };

                            let now = std::time::Instant::now();
                            if now
                                .duration_since(self.last_regulation_update)
                                .as_secs_f64()
                                >= 1.0
                            {
                                self.phase_discharge_power[p] += phase_error * 0.25;
                            }
                            self.phase_discharge_power[p] = self.phase_discharge_power[p]
                                .clamp(-max_phase_charge, max_phase_discharge);

                            self.phase_discharge_power[p]
                        } else {
                            let now = std::time::Instant::now();
                            if now
                                .duration_since(self.last_regulation_update)
                                .as_secs_f64()
                                >= 1.0
                            {
                                self.phase_discharge_power[p] += phase_error * 0.25;
                            }
                            self.phase_discharge_power[p] = self.phase_discharge_power[p]
                                .clamp(-max_phase_charge, max_phase_discharge);
                            self.phase_discharge_power[p]
                        }
                    }
                    PowerManagerMode::MpcOptimizer => {
                        let rates = self.tariff_manager.get_current_rates();
                        let import_rate = rates.import_rate;
                        let export_rate = rates.export_rate;

                        let tz_offset = get_timezone_offset(self.config.timezone.as_deref());
                        let now = chrono::Utc::now().with_timezone(&tz_offset);
                        let now_time = now.time();
                        let demand_window = get_demand_window(Some(&self.config));

                        let (expected_solar, demand_needed, cheap_threshold, _, _) =
                            self.get_persistence_metrics();

                        let required_reserve = demand_needed.min(total_capacity_kwh * 0.95);
                        let reserve_pct =
                            ((required_reserve / total_capacity_kwh.max(1.0)) * 100.0) as u8;
                        let reserve_pct = reserve_pct.max(period.min_charge);

                        let negative_export_prevent =
                            if let Some(crate::config::TariffConfig::Amber {
                                negative_export_prevent,
                                ..
                            }) = self.tariff_manager.config()
                            {
                                *negative_export_prevent
                            } else {
                                false
                            };
                        let low_price_charge = if let Some(crate::config::TariffConfig::Amber {
                            low_price_charge,
                            ..
                        }) = self.tariff_manager.config()
                        {
                            *low_price_charge
                        } else {
                            false
                        };
                        let low_price_threshold =
                            if let Some(crate::config::TariffConfig::Amber {
                                low_price_threshold,
                                ..
                            }) = self.tariff_manager.config()
                            {
                                *low_price_threshold
                            } else {
                                15.0
                            };
                        let high_price_discharge =
                            if let Some(crate::config::TariffConfig::Amber {
                                high_price_discharge,
                                ..
                            }) = self.tariff_manager.config()
                            {
                                *high_price_discharge
                            } else {
                                false
                            };
                        let high_price_threshold =
                            if let Some(crate::config::TariffConfig::Amber {
                                high_price_threshold,
                                ..
                            }) = self.tariff_manager.config()
                            {
                                *high_price_threshold
                            } else {
                                30.0
                            };

                        let negative_export_triggered =
                            negative_export_prevent && export_rate < 0.0;

                        if import_rate < 0.0 || negative_export_triggered {
                            let group_max_charge_pct = phase_group
                                .batteries
                                .iter()
                                .map(|b| b.max_soc_pct)
                                .fold(0.0_f64, |a, b| a.max(b));
                            if avg_soc < group_max_charge_pct {
                                -max_phase_charge
                            } else {
                                0.0
                            }
                        } else if high_price_discharge
                            && export_rate >= high_price_threshold
                            && avg_soc > (reserve_pct + 10) as f64
                        {
                            max_phase_discharge
                        } else if demand_window.is_some_and(|(start, _)| now_time < start)
                            && ((avg_soc / 100.0 * total_capacity_kwh) + expected_solar)
                                < required_reserve
                        {
                            let is_cheap = if low_price_charge {
                                import_rate <= low_price_threshold
                            } else {
                                import_rate < 12.0 || import_rate <= cheap_threshold
                            } || self.config.demand.as_ref().map_or(0.0, |d| d.rate)
                                > 0.0;
                            if is_cheap {
                                -max_phase_charge
                            } else {
                                let now = std::time::Instant::now();
                                if now
                                    .duration_since(self.last_regulation_update)
                                    .as_secs_f64()
                                    >= 1.0
                                {
                                    self.phase_discharge_power[p] += phase_error * 0.25;
                                }
                                self.phase_discharge_power[p] = self.phase_discharge_power[p]
                                    .clamp(-max_phase_charge, max_phase_discharge);
                                self.phase_discharge_power[p]
                            }
                        } else {
                            let now = std::time::Instant::now();
                            if now
                                .duration_since(self.last_regulation_update)
                                .as_secs_f64()
                                >= 1.0
                            {
                                self.phase_discharge_power[p] += phase_error * 0.25;
                            }
                            self.phase_discharge_power[p] = self.phase_discharge_power[p]
                                .clamp(-max_phase_charge, max_phase_discharge);
                            self.phase_discharge_power[p]
                        }
                    }
                    PowerManagerMode::MpcArbitrage => {
                        let rates = self.tariff_manager.get_current_rates();
                        let import_rate = rates.import_rate;
                        let export_rate = rates.export_rate;

                        let tz_offset = get_timezone_offset(self.config.timezone.as_deref());
                        let now = chrono::Utc::now().with_timezone(&tz_offset);
                        let now_time = now.time();
                        let demand_window = get_demand_window(Some(&self.config));

                        let (
                            expected_solar,
                            demand_needed,
                            cheap_threshold,
                            night_needed,
                            night_avg_price,
                        ) = self.get_persistence_metrics();

                        let demand_reserve = demand_needed.min(total_capacity_kwh * 0.95);
                        let total_needed = demand_needed + night_needed;
                        let required_reserve = total_needed.min(total_capacity_kwh * 0.95);

                        let current_charge = (avg_soc / 100.0) * total_capacity_kwh;
                        let is_cheap = if low_price_charge {
                            import_rate <= low_price_threshold
                        } else {
                            import_rate < 12.0 || import_rate <= cheap_threshold
                        } || self.config.demand.as_ref().map_or(0.0, |d| d.rate)
                            > 0.0;
                        let now_before_demand =
                            demand_window.is_none_or(|(start, _)| now_time < start);

                        let target_reserve = if night_avg_price > import_rate * 1.10 {
                            required_reserve
                        } else {
                            demand_reserve
                        };
                        let reserve_pct =
                            ((target_reserve / total_capacity_kwh.max(1.0)) * 100.0) as u8;
                        let reserve_pct = reserve_pct.max(period.min_charge);

                        let negative_export_prevent =
                            if let Some(crate::config::TariffConfig::Amber {
                                negative_export_prevent,
                                ..
                            }) = self.tariff_manager.config()
                            {
                                *negative_export_prevent
                            } else {
                                false
                            };
                        let high_price_discharge =
                            if let Some(crate::config::TariffConfig::Amber {
                                high_price_discharge,
                                ..
                            }) = self.tariff_manager.config()
                            {
                                *high_price_discharge
                            } else {
                                false
                            };
                        let high_price_threshold =
                            if let Some(crate::config::TariffConfig::Amber {
                                high_price_threshold,
                                ..
                            }) = self.tariff_manager.config()
                            {
                                *high_price_threshold
                            } else {
                                30.0
                            };

                        let negative_export_triggered =
                            negative_export_prevent && export_rate < 0.0;

                        if import_rate < 0.0 || negative_export_triggered {
                            let group_max_charge_pct = phase_group
                                .batteries
                                .iter()
                                .map(|b| b.max_soc_pct)
                                .fold(0.0_f64, |a, b| a.max(b));
                            if avg_soc < group_max_charge_pct {
                                -max_phase_charge
                            } else {
                                0.0
                            }
                        } else if high_price_discharge
                            && export_rate >= high_price_threshold
                            && avg_soc > (reserve_pct + 10) as f64
                        {
                            max_phase_discharge
                        } else if now_before_demand
                            && (current_charge + expected_solar) < target_reserve
                            && is_cheap
                        {
                            -max_phase_charge
                        } else {
                            let now = std::time::Instant::now();
                            if now
                                .duration_since(self.last_regulation_update)
                                .as_secs_f64()
                                >= 1.0
                            {
                                self.phase_discharge_power[p] += phase_error * 0.25;
                            }
                            self.phase_discharge_power[p] = self.phase_discharge_power[p]
                                .clamp(-max_phase_charge, max_phase_discharge);
                            self.phase_discharge_power[p]
                        }
                    }
                };

                phase_group.calculate_and_constrain(
                    target_power,
                    &self.config.inverter,
                    &mut self.inverters,
                    &mut self.assist_needed,
                    &mut self.commanded_powers,
                    self.mode,
                    &period,
                    phase_count,
                    negative_export_triggered,
                );

                total_target_power += target_power;
                let (action, reason) = self.describe_decision(
                    &period,
                    is_high_price_discharge,
                    negative_export_triggered,
                    any_low_capacity,
                    neg_import_charge,
                );
                if !trace_set || name_list.iter().any(|n| n == inverter_name) {
                    trace_action = action;
                    trace_reason = reason;
                    trace_effective_min_soc = effective_min_soc;
                    trace_remaining_solar_kwh = remaining_solar_kwh;
                    trace_forecast_adjusted_target_soc = forecast_adjusted_target_soc;
                    trace_set = true;
                }
            }

            let pid_output_w: f64 = self.phase_discharge_power.iter().sum();
            if trace_set {
                self.record_decision_trace(
                    inverter_name,
                    trace_action,
                    trace_reason,
                    total_target_power,
                    pid_output_w,
                    trace_effective_min_soc,
                    trace_remaining_solar_kwh,
                    trace_forecast_adjusted_target_soc,
                );
            }

            let now = std::time::Instant::now();
            if now
                .duration_since(self.last_regulation_update)
                .as_secs_f64()
                >= 1.0
            {
                self.last_regulation_update = now;
            }
        }

        self.commanded_powers.get(inverter_name).copied()
    }

    pub async fn command_group(
        &mut self,
        device_name: &str,
        mqtt_client: &rumqttc::AsyncClient,
        base_topic: &str,
    ) {
        if self.last_mode != Some(self.mode) {
            self.last_mode = Some(self.mode);
            let mode_topic = format!("{}/power_manager/mode", base_topic);
            let _ = mqtt_client
                .publish(
                    &mode_topic,
                    rumqttc::QoS::AtLeastOnce,
                    true,
                    self.mode.to_string(),
                )
                .await;
        }

        if self.last_grid_target != Some(self.grid_target) {
            self.last_grid_target = Some(self.grid_target);
            let target_topic = format!("{}/power_manager/grid_target", base_topic);
            let _ = mqtt_client
                .publish(
                    &target_topic,
                    rumqttc::QoS::AtLeastOnce,
                    true,
                    self.grid_target.to_string(),
                )
                .await;
        }

        // Run control logic to update state/commands
        self.evaluate_and_command(device_name);

        let period_opt = self.get_period().cloned();
        let min_charge = self
            .config
            .period
            .values()
            .map(|p| p.min_charge)
            .min()
            .unwrap_or(10);
        let default_period = BatteryControlPeriod {
            start: "00:00:00".to_string(),
            end: "23:59:59".to_string(),
            min_charge,
            grid_charge: false,
            force_discharge: None,
            grace: false,
            prefer_battery: false,
            min_charge_hysteresis: None,
            ignore_cost_margin: false,
        };
        let period = period_opt.unwrap_or(default_period);

        let amber = self.extract_amber_config();
        let AmberTariffParams {
            high_price_dynamic,
            high_price_reserve_soc,
            ..
        } = amber;
        let rates = self.tariff_manager.get_current_rates();
        let export_rate = rates.export_rate;
        let dynamic_threshold = if amber.high_price_dynamic {
            self.tariff_manager.get_dynamic_export_threshold()
        } else {
            None
        };
        let (is_high_price_discharge, negative_export_triggered) =
            self.resolve_amber_discharge_flags(&amber, export_rate, dynamic_threshold);

        if self.linked_batteries {
            // Build global group
            let mut batteries = Vec::new();
            for (name, inv_cfg) in &self.config.inverter {
                if !inv_cfg.has_battery() {
                    continue;
                }
                let state = self.inverters.get(name).cloned().unwrap_or_default();
                let calc_cap = self.inferred_battery_capacities.get(name).copied();
                let cap_kwh = calc_cap
                    .or_else(|| inv_cfg.battery_capacity.filter(|&c| c > 0.0))
                    .unwrap_or(13.8);
                let soc = state.battery_capacity as f64;
                let min_pct = if self.mode == PowerManagerMode::MaximumFeedin {
                    inv_cfg.min_charge_pct.unwrap_or(10) as f64
                } else if is_high_price_discharge && self.mode == PowerManagerMode::Auto {
                    let reserve = if high_price_dynamic || high_price_reserve_soc.is_some() {
                        high_price_reserve_soc.unwrap_or(50)
                    } else {
                        inv_cfg.min_charge_pct.unwrap_or(10)
                    };
                    reserve.max(inv_cfg.min_charge_pct.unwrap_or(0)) as f64
                } else {
                    period.min_charge.max(inv_cfg.min_charge_pct.unwrap_or(0)) as f64
                };
                let max_pct = inv_cfg.max_charge_pct.unwrap_or(95) as f64;

                let battery = crate::battery_group::Battery {
                    name: name.clone(),
                    capacity_wh: cap_kwh * 1000.0,
                    current_soc_pct: soc,
                    min_soc_pct: min_pct,
                    max_soc_pct: max_pct,
                    max_charge_power_w: inv_cfg.max_charge,
                    max_discharge_power_w: inv_cfg.max_discharge,
                };
                batteries.push(battery);
            }
            let global_group = crate::battery_group::BatteryGroup::new(batteries);

            // Re-calculate target power
            let max_total_charge = self.max_total_charge_power;
            let max_total_discharge = self.max_total_discharge_power;
            let total_pv: f64 = self
                .inverters
                .values()
                .map(|inv| inv.pv1_power + inv.pv2_power)
                .sum();
            let any_low_capacity = self.check_low_capacity(&global_group.batteries, &period);
            let import_rate = self.tariff_manager.get_current_rates().import_rate;
            let neg_import_charge =
                self.is_negative_import_charge_active(&global_group.batteries, import_rate);

            let target_power = match self.mode {
                PowerManagerMode::ChargeBatteries => -max_total_charge,
                PowerManagerMode::MaximumFeedin => max_total_discharge,
                PowerManagerMode::Auto => {
                    if is_high_price_discharge {
                        if global_group
                            .batteries
                            .iter()
                            .any(|b| b.current_soc_pct > b.min_soc_pct)
                        {
                            max_total_discharge
                        } else {
                            0.0
                        }
                    } else if let Some(fd_w) = period.force_discharge {
                        if global_group
                            .batteries
                            .iter()
                            .any(|b| b.current_soc_pct > b.min_soc_pct)
                        {
                            fd_w.min(max_total_discharge)
                        } else {
                            self.total_discharge_power
                        }
                    } else if neg_import_charge {
                        self.total_discharge_power = 0.0;
                        -max_total_charge
                    } else if period.grid_charge && any_low_capacity {
                        -max_total_charge
                    } else if any_low_capacity && period.prefer_battery {
                        (-total_pv).max(-max_total_charge)
                    } else {
                        self.total_discharge_power
                    }
                }
                _ => self.total_discharge_power,
            };

            let num_inverters = self.config_inverters_count as f64;
            global_group
                .command_inverters(
                    target_power,
                    mqtt_client,
                    base_topic,
                    &self.config.inverter,
                    &mut self.inverters,
                    &mut self.assist_needed,
                    &mut self.commanded_powers,
                    &mut self.last_command_published,
                    self.mode,
                    &period,
                    num_inverters,
                    negative_export_triggered,
                )
                .await;
        } else {
            // Unlinked
            if let Some(inv_cfg) = self.config.inverter.get(device_name) {
                if !inv_cfg.has_battery() {
                    return;
                }
                let phase = inv_cfg.phase;
                let phase_inverters: Vec<String> = self
                    .config
                    .inverter
                    .iter()
                    .filter(|(_, cfg)| cfg.phase == phase)
                    .map(|(name, _)| name.clone())
                    .collect();

                let mut phase_batteries = Vec::new();
                for name in &phase_inverters {
                    if let Some(cfg) = self.config.inverter.get(name) {
                        if !cfg.has_battery() {
                            continue;
                        }
                        let state = self.inverters.get(name).cloned().unwrap_or_default();
                        let calc_cap = self.inferred_battery_capacities.get(name).copied();
                        let cap_kwh = calc_cap
                            .or_else(|| cfg.battery_capacity.filter(|&c| c > 0.0))
                            .unwrap_or(13.8);
                        let soc = state.battery_capacity as f64;
                        let min_pct = if self.mode == PowerManagerMode::MaximumFeedin {
                            cfg.min_charge_pct.unwrap_or(10) as f64
                        } else if is_high_price_discharge && self.mode == PowerManagerMode::Auto {
                            let reserve = if high_price_dynamic || high_price_reserve_soc.is_some()
                            {
                                high_price_reserve_soc.unwrap_or(50)
                            } else {
                                cfg.min_charge_pct.unwrap_or(10)
                            };
                            reserve.max(cfg.min_charge_pct.unwrap_or(0)) as f64
                        } else {
                            period.min_charge.max(cfg.min_charge_pct.unwrap_or(0)) as f64
                        };
                        let max_pct = cfg.max_charge_pct.unwrap_or(95) as f64;

                        let battery = crate::battery_group::Battery {
                            name: name.clone(),
                            capacity_wh: cap_kwh * 1000.0,
                            current_soc_pct: soc,
                            min_soc_pct: min_pct,
                            max_soc_pct: max_pct,
                            max_charge_power_w: cfg.max_charge,
                            max_discharge_power_w: cfg.max_discharge,
                        };
                        phase_batteries.push(battery);
                    }
                }
                let phase_group = crate::battery_group::BatteryGroup::new(phase_batteries);

                // Re-calculate target power
                let max_phase_charge = inv_cfg.max_charge;
                let max_phase_discharge = inv_cfg.max_discharge;
                let phase_count = phase_inverters.len().max(1) as f64;

                let phase_discharge = self
                    .phase_discharge_power
                    .get(phase)
                    .copied()
                    .unwrap_or_else(|| {
                        eprintln!("Phase {} out of bounds (max 15)", phase);
                        0.0
                    });

                let target_power = match self.mode {
                    PowerManagerMode::ChargeBatteries => -max_phase_charge,
                    PowerManagerMode::MaximumFeedin => max_phase_discharge,
                    PowerManagerMode::Auto => {
                        if is_high_price_discharge {
                            if phase_group
                                .batteries
                                .iter()
                                .any(|b| b.current_soc_pct > b.min_soc_pct)
                            {
                                max_phase_discharge
                            } else {
                                0.0
                            }
                        } else if let Some(fd_w) = period.force_discharge {
                            if phase_group
                                .batteries
                                .iter()
                                .any(|b| b.current_soc_pct > b.min_soc_pct)
                            {
                                (fd_w / phase_count).min(max_phase_discharge)
                            } else {
                                phase_discharge
                            }
                        } else {
                            phase_discharge
                        }
                    }
                    _ => phase_discharge,
                };

                phase_group
                    .command_inverters(
                        target_power,
                        mqtt_client,
                        base_topic,
                        &self.config.inverter,
                        &mut self.inverters,
                        &mut self.assist_needed,
                        &mut self.commanded_powers,
                        &mut self.last_command_published,
                        self.mode,
                        &period,
                        phase_count,
                        negative_export_triggered,
                    )
                    .await;
            }
        }
    }

    #[allow(dead_code)]
    fn discharge_at(
        in_cfg: &BatteryControlInverter,
        period: &BatteryControlPeriod,
        mut power: f64,
        battery_capacity: u8,
    ) -> i32 {
        if let Some(fd) = period.force_discharge {
            power = fd;
        }

        if power > in_cfg.max_discharge {
            power = in_cfg.max_discharge;
        }

        if power < -in_cfg.max_charge {
            power = -in_cfg.max_charge;
        }

        let min_limit = period.min_charge.max(in_cfg.min_charge_pct.unwrap_or(0));
        if battery_capacity <= min_limit && power > 0.0 {
            power = 0.0;
        }

        let max_limit = in_cfg.max_charge_pct.unwrap_or(100);
        if battery_capacity >= max_limit && power <= 0.0 {
            power = 0.0;
        }

        -power as i32
    }

    pub fn calculate_aggregates(&self) -> HashMap<String, f64> {
        let mut aggregates = HashMap::new();

        let total_solar_production: f64 = self
            .inverters
            .values()
            .map(|inv| inv.pv1_power + inv.pv2_power)
            .sum();

        let total_charging: f64 = self
            .inverters
            .values()
            .map(|inv| {
                if inv.battery_power < 0.0 {
                    -inv.battery_power
                } else {
                    0.0
                }
            })
            .sum();

        let total_discharging: f64 = self
            .inverters
            .values()
            .map(|inv| {
                if inv.battery_power > 0.0 {
                    inv.battery_power
                } else {
                    0.0
                }
            })
            .sum();

        let total_battery_power: f64 = self.inverters.values().map(|inv| inv.battery_power).sum();

        let grid_power = self.total_power;

        // total_consumption = solar + grid + battery_power
        // (where battery_power is positive when discharging, negative when charging)
        let total_consumption =
            (total_solar_production + grid_power + total_battery_power).max(0.0);

        let total_grid_power_used_for_charging = if grid_power > 0.0 && total_charging > 0.0 {
            grid_power.min(total_charging)
        } else {
            0.0
        };

        aggregates.insert("Total Solar Production".to_string(), total_solar_production);
        aggregates.insert(
            "Total Grid Power Used for Charging".to_string(),
            total_grid_power_used_for_charging,
        );
        aggregates.insert("Total Consumption".to_string(), total_consumption);
        aggregates.insert("Total Charging".to_string(), total_charging);
        aggregates.insert("Total Discharging".to_string(), total_discharging);
        aggregates.insert("Usage".to_string(), total_consumption);

        // Power Budget Calculations
        let power_budget =
            crate::power_budget::calculate_power_budget(total_solar_production, total_consumption);
        aggregates.insert("Power Budget".to_string(), power_budget);

        // Power Budget with Charging Calculations
        let power_budget_with_charging = crate::power_budget::calculate_power_budget_with_charging(
            total_solar_production,
            total_charging,
            total_consumption,
        );
        aggregates.insert(
            "Power Budget with charging".to_string(),
            power_budget_with_charging,
        );
        aggregates.insert(
            "Power Budget with Charging".to_string(),
            power_budget_with_charging,
        );

        let rates = self.tariff_manager.get_current_rates();
        let battery_unit_cost = self.get_battery_unit_cost(rates.export_rate);
        let (total_kwh, avg_soc) = self.calculate_battery_kwh_and_soc();

        aggregates.insert("Stored Battery Unit Cost".to_string(), battery_unit_cost);
        aggregates.insert("Battery Stored Energy".to_string(), total_kwh);
        aggregates.insert("Total Battery SoC".to_string(), avg_soc);
        if rates.import_rate.is_finite() {
            aggregates.insert("Import Price".to_string(), rates.import_rate);
        }
        if rates.export_rate.is_finite() {
            aggregates.insert("Export Price".to_string(), rates.export_rate);
        }
        if let Some(cutoff) = self.tariff_manager.get_dynamic_export_threshold() {
            if cutoff.is_finite() {
                aggregates.insert("Dynamic Export Cutoff".to_string(), cutoff);
            }
        }
        aggregates.insert(
            "High Price Discharge Active".to_string(),
            if self.high_price_discharge_active {
                1.0
            } else {
                0.0
            },
        );
        if let Some(v) = self.last_energy_to_dump_kwh.filter(|v| v.is_finite()) {
            aggregates.insert("Energy To Dump".to_string(), v);
        }
        if let Some(v) = self
            .last_expected_load_until_solar_kwh
            .filter(|v| v.is_finite())
        {
            aggregates.insert("Expected Load Until Solar".to_string(), v);
        }
        if let Some(v) = self.last_forecast_peak_export.filter(|v| v.is_finite()) {
            aggregates.insert("Forecast Peak Export".to_string(), v);
        }

        aggregates
    }

    fn get_monthly_peak_draw(&mut self) -> f64 {
        let tz_offset = get_timezone_offset(self.config.timezone.as_deref());
        let now = chrono::Utc::now().with_timezone(&tz_offset);
        let current_month = (now.year(), now.month());

        if let Some(&(cached_month, val)) = self
            .cached_monthly_peak
            .get_if_fresh(std::time::Duration::from_secs(600))
        {
            if cached_month == current_month {
                return val;
            }
        }

        let demand_window = get_demand_window(Some(&self.config));
        if demand_window.is_none() {
            return 0.0;
        }
        let (demand_start, demand_end) = demand_window.unwrap();
        let mains_source = self.config.source.as_deref().unwrap_or("MainsMeter");

        let start_of_month = match tz_offset.with_ymd_and_hms(now.year(), now.month(), 1, 0, 0, 0) {
            chrono::LocalResult::Single(t) => t,
            _ => return 0.0,
        };
        let start_epoch = start_of_month.timestamp();

        let topic = format!("{}/Total system power", mains_source);
        let records =
            match crate::database::get_telemetry_history(&self.db_path, &topic, start_epoch) {
                Ok(r) => r,
                Err(_) => return 0.0,
            };

        let mut peak = 0.0;
        for (ts, val) in records {
            let dt = chrono::Utc
                .timestamp_opt(ts, 0)
                .single()
                .map(|utc| utc.with_timezone(&tz_offset))
                .unwrap_or_else(|| chrono::Utc::now().with_timezone(&tz_offset));

            let dt_time = dt.time();
            if is_time_in_window(dt_time, demand_start, demand_end) && val > peak {
                peak = val;
            }
        }

        self.cached_monthly_peak.set((current_month, peak));
        peak
    }

    pub fn clear_metrics_cache(&mut self) {
        self.cached_metrics.clear();
        self.cached_solar_forecast.clear();
        self.cached_monthly_peak.clear();
    }

    fn get_persistence_metrics(&mut self) -> (f64, f64, f64, f64, f64) {
        if let Some(&cached) = self
            .cached_metrics
            .get_if_fresh(std::time::Duration::from_secs(300))
        {
            return cached;
        }
        let metrics = self.compute_persistence_metrics();
        self.cached_metrics.set(metrics);
        metrics
    }

    fn compute_persistence_metrics(&self) -> (f64, f64, f64, f64, f64) {
        let demand_window = get_demand_window(Some(&self.config));
        let mains_source = self.config.source.as_deref().unwrap_or("MainsMeter");

        let now = chrono::Local::now().timestamp();
        let since = now - 86400; // 24 hours ago

        let rows = match crate::database::get_all_telemetry_in_range(&self.db_path, since, now) {
            Ok(r) => r,
            Err(_) => return (0.0, 0.0, 12.0, 0.0, 30.0),
        };

        use std::collections::BTreeMap;
        struct RawGroup {
            solar: f64,
            load: Option<f64>,
            import_price: Option<f64>,
        }
        let mut groups: BTreeMap<i64, RawGroup> = BTreeMap::new();

        for (ts, topic, val) in rows {
            let entry = groups.entry(ts).or_insert(RawGroup {
                solar: 0.0,
                load: None,
                import_price: None,
            });

            if topic.ends_with("/PV1 Power")
                || topic.ends_with("/PV2 Power")
                || topic.contains("/Input 1 Power")
                || topic.contains("/Input 2 Power")
            {
                entry.solar += val;
            } else if topic == format!("{}/Total system power", mains_source) {
                entry.load = Some(val);
            } else if topic == "tariff/import_price" {
                entry.import_price = Some(val);
            }
        }

        let keys: Vec<i64> = groups.keys().cloned().collect();
        if keys.len() < 2 {
            return (0.0, 0.0, 12.0, 0.0, 30.0);
        }

        let mut expected_solar_kwh = 0.0;
        let mut forecast_used = false;

        let tz_offset = get_timezone_offset(self.config.timezone.as_deref());
        let now = chrono::Utc::now().with_timezone(&tz_offset);
        let now_ts = now.timestamp();
        let demand_start_time = demand_window
            .map(|(start, _)| start)
            .unwrap_or_else(|| NaiveTime::from_hms_opt(17, 0, 0).unwrap());
        let mut end_dt = now
            .date_naive()
            .and_time(demand_start_time)
            .and_local_timezone(tz_offset)
            .single()
            .map(|dt| dt.timestamp())
            .unwrap_or(now_ts);

        let start_ts = if now_ts >= end_dt {
            let tomorrow = now + chrono::Duration::days(1);
            end_dt = tomorrow
                .date_naive()
                .and_time(demand_start_time)
                .and_local_timezone(tz_offset)
                .single()
                .map(|dt| dt.timestamp())
                .unwrap_or(now_ts);
            tomorrow
                .date_naive()
                .and_time(NaiveTime::from_hms_opt(10, 0, 0).unwrap())
                .and_local_timezone(tz_offset)
                .single()
                .map(|dt| dt.timestamp())
                .unwrap_or(now_ts)
        } else {
            now_ts
        };

        if let Ok(records) =
            crate::database::load_solar_forecast_range(&self.db_path, start_ts, end_dt)
        {
            let mut prev_ts = None;
            let mut sum_kwh = 0.0;
            let mut points = 0;
            for (ts, val) in records {
                if let Some(pts) = prev_ts {
                    let diff = (ts - pts) as f64 / 3600.0;
                    if diff > 0.0 && diff <= 2.0 {
                        sum_kwh += (val / 1000.0) * diff;
                        points += 1;
                    }
                } else {
                    let diff = (ts - start_ts) as f64 / 3600.0;
                    if diff > 0.0 && diff <= 2.0 {
                        sum_kwh += (val / 1000.0) * diff;
                        points += 1;
                    }
                }
                prev_ts = Some(ts);
            }
            if points > 0 {
                expected_solar_kwh = sum_kwh;
                forecast_used = true;
                println!(
                    "Using Open-Meteo weather forecast for solar predictions: {:.2} kWh",
                    expected_solar_kwh
                );
            }
        }

        let mut demand_energy_needed_kwh = 0.0;
        let mut import_prices = Vec::new();

        let night_start = demand_window
            .map(|(_, end)| end)
            .unwrap_or_else(|| NaiveTime::from_hms_opt(20, 0, 0).unwrap());
        let night_end = NaiveTime::from_hms_opt(6, 0, 0).unwrap();
        let mut night_energy_needed_kwh = 0.0;
        let mut night_prices = Vec::new();

        for i in 0..keys.len() - 1 {
            let ts = keys[i];
            let next_ts = keys[i + 1];
            let duration_hours = (next_ts - ts) as f64 / 3600.0;
            if duration_hours > 2.0 {
                continue; // ignore huge gaps
            }

            let g = &groups[&ts];
            let solar = g.solar;
            let load = g.load.unwrap_or(0.0);

            let dt = chrono::Utc
                .timestamp_opt(ts, 0)
                .single()
                .map(|utc| utc.with_timezone(&tz_offset))
                .unwrap_or_else(|| chrono::Utc::now().with_timezone(&tz_offset));
            let dt_time = dt.time();

            if !forecast_used && demand_window.is_some_and(|(start, _)| dt_time < start) {
                expected_solar_kwh += (solar / 1000.0) * duration_hours;
            }

            if demand_window.is_some_and(|(start, end)| is_time_in_window(dt_time, start, end)) {
                let net_power = load - solar;
                if net_power > 0.0 {
                    demand_energy_needed_kwh += (net_power / 1000.0) * duration_hours;
                }
            }

            if is_time_in_window(dt_time, night_start, night_end) {
                let net_power = load - solar;
                if net_power > 0.0 {
                    night_energy_needed_kwh += (net_power / 1000.0) * duration_hours;
                }
                if let Some(price) = g.import_price {
                    night_prices.push(price);
                }
            }

            if let Some(price) = g.import_price {
                import_prices.push(price);
            }
        }

        import_prices.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let cheap_threshold_price = if !import_prices.is_empty() {
            let idx = import_prices.len() / 5;
            import_prices[idx]
        } else {
            12.0
        };

        let night_average_price = if !night_prices.is_empty() {
            night_prices.iter().sum::<f64>() / night_prices.len() as f64
        } else {
            30.0
        };

        (
            expected_solar_kwh,
            demand_energy_needed_kwh,
            cheap_threshold_price,
            night_energy_needed_kwh,
            night_average_price,
        )
    }
}

fn parse_time(s: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(s, "%H:%M:%S")
        .or_else(|_| NaiveTime::parse_from_str(s, "%k:%M:%S"))
        .or_else(|_| NaiveTime::parse_from_str(s, "%I:%M:%S %p"))
        .or_else(|_| NaiveTime::parse_from_str(s, "%H:%M"))
        .or_else(|_| NaiveTime::parse_from_str(s, "%k:%M"))
        .ok()
}

pub async fn run_power_manager_queue_task(
    config: SolaxBatteryControlConfig,
    mqtt_config: crate::config::MqttBrokerConfig,
    mut rx_telemetry: tokio::sync::mpsc::Receiver<crate::dispatch_manager::TelemetryBatch>,
    mut rx_command: tokio::sync::mpsc::Receiver<crate::dispatch_manager::DriverCommand>,
    tx_dispatch_agg: tokio::sync::mpsc::Sender<crate::dispatch_manager::TelemetryBatch>,
    cancel_token: CancellationToken,
    db_path: String,
) {
    let base_topic = mqtt_config
        .base_topic
        .clone()
        .unwrap_or_else(|| "sensors".to_string());
    let (mqtt_client, mut eventloop) =
        crate::mqtt_helper::create_mqtt_client("powerscraper-power-manager", &mqtt_config);

    let cancel_eventloop = cancel_token.clone();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = cancel_eventloop.cancelled() => break,
                _ = eventloop.poll() => {}
            }
        }
    });

    let pm = Arc::new(Mutex::new(PowerManager::new(
        config.clone(),
        base_topic.clone(),
    )));

    let inverter_names: Vec<String> = config.inverter.keys().cloned().collect();
    let cached_caps = update_all_inferred_capacities(&db_path, &inverter_names);
    {
        let mut pm_lock = pm.lock().await;
        pm_lock.inferred_battery_capacities = cached_caps;
        pm_lock.db_path = db_path.clone();
        if let Some((energy_kwh, total_cost_cents)) =
            crate::database::load_battery_energy_state(&db_path)
        {
            println!(
                "Loaded persisted battery energy state: {:.2} kWh @ total cost {:.2} cents",
                energy_kwh, total_cost_cents
            );
            pm_lock.battery_energy_kwh = energy_kwh;
            pm_lock.battery_total_cost = total_cost_cents;
        }
    }

    let mqtt_enabled = mqtt_config.is_enabled();
    let tm = {
        let pm_lock = pm.lock().await;
        let active_mode = pm_lock.mode.to_string();
        let grid_target = pm_lock.grid_target;
        let aggregates = pm_lock.calculate_aggregates();
        let rates = pm_lock.tariff_manager.get_current_rates();
        let unit_cost = pm_lock.get_battery_unit_cost(rates.export_rate);
        let (total_kwh, avg_soc) = pm_lock.calculate_battery_kwh_and_soc();
        let decision_trace = pm_lock.last_decision_trace.clone();
        let tm = pm_lock.tariff_manager.clone();
        drop(pm_lock);

        let mut status = crate::web_server::get_system_status_lock();
        status.active_mode = active_mode;
        status.grid_target = grid_target;
        status.mqtt_enabled = mqtt_enabled;
        status.usage = aggregates.get("Usage").copied();
        status.power_budget = aggregates.get("Power Budget").copied();
        status.power_budget_with_charging = aggregates.get("Power Budget with charging").copied();
        status.import_price = Some(rates.import_rate);
        status.export_price = Some(rates.export_rate);
        status.battery_unit_cost = Some(unit_cost);
        status.battery_kwh = Some(total_kwh);
        status.battery_soc = Some(avg_soc);
        status.decision_trace = decision_trace;

        tm
    };
    let cancel_token_clone = cancel_token.clone();
    tokio::spawn(async move {
        tm.start_background_loop(cancel_token_clone).await;
    });

    let cancel_token_weather = cancel_token.clone();
    let db_path_weather = db_path.clone();
    tokio::spawn(async move {
        run_weather_fetcher_task(db_path_weather, cancel_token_weather).await;
    });

    println!("Power Manager queue processor running...");

    let history_config = crate::config::Config::load_from_db(&db_path)
        .ok()
        .and_then(|c| c.history);
    let history_enabled = history_config.as_ref().map(|h| h.enabled).unwrap_or(true);
    let retention_days = history_config.as_ref().and_then(|h| h.retention_days);

    if history_enabled {
        if let Err(e) = init_history_db(&db_path) {
            eprintln!("Failed to initialize telemetry history table: {}", e);
        }
    }

    let mut last_threshold_calc = std::time::Instant::now();
    let mut history_ticker = tokio::time::interval(Duration::from_secs(60));

    loop {
        tokio::select! {
            _ = cancel_token.cancelled() => {
                println!("Power Manager queue processor shutting down...");
                break;
            }
            _ = history_ticker.tick() => {
                if history_enabled {
                    crate::database::flush_pending_history_to_db(&db_path, retention_days);
                }

                if last_threshold_calc.elapsed() >= Duration::from_secs(24 * 3600) {
                    if let Ok(thresholds) = calculate_price_thresholds(&db_path) {
                        if let Ok(mut status) = crate::web_server::get_system_status().lock() {
                            status.price_thresholds = Some(thresholds);
                        }
                        last_threshold_calc = std::time::Instant::now();
                    }
                    let inv_names: Vec<String> = config.inverter.keys().cloned().collect();
                    recalculate_and_store_inferred_capacities(&db_path, &inv_names);
                }
            }
            Some(cmd) = rx_command.recv() => {
                let mut pm_lock = pm.lock().await;
                match cmd {
                    crate::dispatch_manager::DriverCommand::SetMode { mode } => {
                        if let Ok(new_mode) = mode.parse::<PowerManagerMode>() {
                            pm_lock.mode = new_mode;
                            println!("Power Manager mode set via queue to: {}", new_mode);
                            if let Ok(mut status) = crate::web_server::get_system_status().lock() {
                                status.active_mode = new_mode.to_string();
                            }
                            let inv_names: Vec<String> = pm_lock.config.inverter.keys().cloned().collect();
                            for inv in inv_names {
                                pm_lock.command_group(&inv, &mqtt_client, &base_topic).await;
                            }
                        }
                    }
                    crate::dispatch_manager::DriverCommand::SetGridTarget { watts } => {
                        pm_lock.grid_target = watts;
                        println!("Power Manager grid target set via queue to: {}", watts);
                        if let Ok(mut status) = crate::web_server::get_system_status().lock() {
                            status.grid_target = watts;
                        }
                        let inv_names: Vec<String> = pm_lock.config.inverter.keys().cloned().collect();
                        for inv in inv_names {
                            pm_lock.command_group(&inv, &mqtt_client, &base_topic).await;
                        }
                    }
                    _ => {}
                }
            }
            Some(batch) = rx_telemetry.recv() => {
                let mut pm_lock = pm.lock().await;
                let mut state_changed = false;

                let source_opt = pm_lock.config.source.clone();
                let is_source = source_opt.as_ref().map(|s| s == &batch.device_name).unwrap_or(false);

                let mut meter_power_val = None;

                for (metric, &val) in &batch.metrics {
                    if is_source {
                        if metric == "Total system power" {
                            pm_lock.total_power = val;
                            meter_power_val = Some(val);
                            state_changed = true;
                        } else if metric == "Phase 1 power" {
                            pm_lock.phase_power[1] = val;
                            state_changed = true;
                        } else if metric == "Phase 2 power" {
                            pm_lock.phase_power[2] = val;
                            state_changed = true;
                        } else if metric == "Phase 3 power" {
                            pm_lock.phase_power[3] = val;
                            state_changed = true;
                        }
                    }

                    if let Some(inv_cfg) = pm_lock.config.inverter.get(&batch.device_name) {
                        let mut state = pm_lock.inverters.get(&batch.device_name).cloned().unwrap_or_default();
                        let mut updated = false;

                        if metric == "Battery Capacity" {
                            state.battery_capacity = val as u8;
                            updated = true;
                        } else if metric == "Battery Power" {
                            state.battery_power = val;
                            updated = true;
                        } else if metric == "PV1 Power" {
                            state.pv1_power = val;
                            updated = true;
                        } else if metric == "PV2 Power" {
                            state.pv2_power = val;
                            updated = true;
                        } else if metric == "Measured Power" {
                            state.measured_power = val;
                            updated = true;
                            if pm_lock.config.source.is_none() {
                                let phase = inv_cfg.phase;
                                pm_lock.handle_inverter_power(&batch.device_name, phase, val);
                            }
                        } else if metric == "BMS Max Charge Current" {
                            state.bms_max_charge_current = Some(val);
                            updated = true;
                        } else if metric == "Battery Voltage" {
                            state.battery_voltage = Some(val);
                            updated = true;
                        }

                        if updated {
                            state.has_telemetry = true;
                            pm_lock.inverters.insert(batch.device_name.clone(), state);
                            state_changed = true;
                        }
                    }
                }

                if state_changed {
                    if pm_lock.linked_batteries {
                        if let Some(first_inv) = pm_lock.config.inverter.keys().next().cloned() {
                            pm_lock.command_group(&first_inv, &mqtt_client, &base_topic).await;
                        }
                    } else {
                        let inv_names: Vec<String> = pm_lock.config.inverter.keys().cloned().collect();
                        for inv in inv_names {
                            pm_lock.command_group(&inv, &mqtt_client, &base_topic).await;
                        }
                    }

                    let aggregates = pm_lock.calculate_aggregates();
                    let active_mode = pm_lock.mode.to_string();
                    let grid_target = pm_lock.grid_target;
                    let rates = pm_lock.tariff_manager.get_current_rates();
                    let battery_unit_cost = pm_lock.get_battery_unit_cost(rates.export_rate);
                    let (total_kwh, avg_soc) = pm_lock.calculate_battery_kwh_and_soc();
                    let decision_trace = pm_lock.last_decision_trace.clone();

                    drop(pm_lock);

                    let mut status = crate::web_server::get_system_status_lock();
                    if let Some(val) = meter_power_val {
                        status.meter_power = val;
                        status.meter_last_updated = Some(
                            std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_secs(),
                        );
                    }
                    status.usage = aggregates.get("Usage").copied();
                    status.power_budget = aggregates.get("Power Budget").copied();
                    status.power_budget_with_charging =
                        aggregates.get("Power Budget with charging").copied();
                    status.active_mode = active_mode;
                    status.grid_target = grid_target;
                    status.mqtt_enabled = mqtt_enabled;
                    status.import_price = Some(rates.import_rate);
                    status.export_price = Some(rates.export_rate);
                    status.battery_unit_cost = Some(battery_unit_cost);
                    status.battery_kwh = Some(total_kwh);
                    status.battery_soc = Some(avg_soc);
                    status.decision_trace = decision_trace;

                    let agg_batch = crate::dispatch_manager::TelemetryBatch {
                        device_name: "aggregate".to_string(),
                        timestamp: chrono::Utc::now().timestamp(),
                        metrics: aggregates,
                    };
                    let _ = tx_dispatch_agg.try_send(agg_batch);
                }
            }
        }
    }
}

pub mod simulation;
pub use simulation::*;

pub mod weather;
pub use weather::*;

#[cfg(test)]
mod tests;
