#![allow(dead_code)]

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "kebab-case")]
pub struct SolaxWifiConfig {
    #[serde(alias = "poll_period")]
    pub poll_period: f64,
    pub timeout: f64,
    pub inverters: Vec<String>,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "kebab-case")]
pub struct SolaxModbusConfig {
    #[serde(alias = "poll_period")]
    pub poll_period: f64,
    pub timeout: f64,
    #[serde(alias = "power_budget_avg_samples")]
    pub power_budget_avg_samples: Option<usize>,
    #[serde(alias = "installer_password")]
    pub installer_password: Option<u16>,
    pub inverters: Vec<String>,
    pub hostnames: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "kebab-case")]
pub struct SolaxG4ModbusConfig {
    #[serde(alias = "poll_period")]
    pub poll_period: f64,
    pub timeout: f64,
    #[serde(alias = "power_budget_avg_samples")]
    pub power_budget_avg_samples: Option<usize>,
    #[serde(alias = "installer_password")]
    pub installer_password: Option<u16>,
    pub inverters: Vec<String>,
    pub hostnames: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "kebab-case")]
pub struct SolaxG3ModbusConfig {
    #[serde(alias = "poll_period")]
    pub poll_period: f64,
    pub timeout: f64,
    #[serde(alias = "power_budget_avg_samples")]
    pub power_budget_avg_samples: Option<usize>,
    #[serde(alias = "installer_password")]
    pub installer_password: Option<u16>,
    pub inverters: Vec<String>,
    pub hostnames: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "kebab-case")]
pub struct FoxessModbusConfig {
    #[serde(alias = "poll_period")]
    pub poll_period: f64,
    #[serde(default = "default_foxess_timeout")]
    pub timeout: f64,
    #[serde(alias = "power_budget_avg_samples")]
    pub power_budget_avg_samples: Option<usize>,
    #[serde(default = "default_foxess_slave_id")]
    pub slave_id: Option<u8>,
    #[serde(default)]
    pub model: Option<String>,
    pub inverters: Vec<String>,
    pub hostnames: Option<Vec<String>>,
}

fn default_foxess_timeout() -> f64 {
    5.0
}

fn default_foxess_slave_id() -> Option<u8> {
    Some(247)
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "kebab-case")]
pub struct SerialMeterConfig {
    #[serde(alias = "poll_period")]
    pub poll_period: f64,
    #[serde(default, alias = "extended_poll_period")]
    pub extended_poll_period: Option<f64>,
    pub timeout: f64,
    pub baud: u32,
    pub parity: String, // 'N', 'E', 'O'
    pub stopbits: u8,
    pub ports: Vec<String>,
    #[serde(default)]
    pub watchdog_timeout: Option<u64>,
    #[serde(default)]
    pub invert: Option<bool>,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "kebab-case")]
pub struct MQTTPowerMeterDeviceConfig {
    pub broker: String,
    pub port: Option<u16>,
    #[serde(alias = "topic_total")]
    pub topic_total: Option<String>,
    #[serde(alias = "topic_phase1")]
    pub topic_phase1: Option<String>,
    #[serde(alias = "topic_phase2")]
    pub topic_phase2: Option<String>,
    #[serde(alias = "topic_phase3")]
    pub topic_phase3: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,
    #[serde(alias = "poll_period")]
    pub poll_period: Option<f64>,
    #[serde(default)]
    pub watchdog_timeout: Option<u64>,
    #[serde(default)]
    pub invert: Option<bool>,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "kebab-case")]
pub struct MQTTPowerMeterConfig {
    #[serde(alias = "poll_period")]
    pub poll_period: Option<f64>,
    pub meters: Vec<String>,
    #[serde(flatten)]
    pub meter_devices: HashMap<String, MQTTPowerMeterDeviceConfig>,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "kebab-case")]
pub struct MQTTInverterDeviceConfig {
    pub broker: Option<String>,
    pub port: Option<u16>,
    pub username: Option<String>,
    pub password: Option<String>,

    #[serde(alias = "topic_pv1_power")]
    pub topic_pv1_power: Option<String>,
    #[serde(alias = "topic_pv2_power")]
    pub topic_pv2_power: Option<String>,
    #[serde(alias = "topic_pv1_voltage")]
    pub topic_pv1_voltage: Option<String>,
    #[serde(alias = "topic_pv2_voltage")]
    pub topic_pv2_voltage: Option<String>,
    #[serde(alias = "topic_pv1_current")]
    pub topic_pv1_current: Option<String>,
    #[serde(alias = "topic_pv2_current")]
    pub topic_pv2_current: Option<String>,
    #[serde(alias = "topic_grid_voltage")]
    pub topic_grid_voltage: Option<String>,
    #[serde(alias = "topic_grid_current")]
    pub topic_grid_current: Option<String>,
    #[serde(alias = "topic_grid_power")]
    pub topic_grid_power: Option<String>,
    #[serde(alias = "topic_frequency")]
    pub topic_frequency: Option<String>,
    #[serde(alias = "topic_temperature")]
    pub topic_temperature: Option<String>,
    #[serde(alias = "topic_energy_today")]
    pub topic_energy_today: Option<String>,
    #[serde(alias = "topic_energy_total")]
    pub topic_energy_total: Option<String>,
    #[serde(alias = "topic_battery_capacity")]
    pub topic_battery_capacity: Option<String>,
    #[serde(alias = "topic_battery_power")]
    pub topic_battery_power: Option<String>,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "kebab-case")]
pub struct MQTTInverterConfig {
    pub inverters: Vec<String>,
    #[serde(flatten)]
    pub inverter_devices: HashMap<String, MQTTInverterDeviceConfig>,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct EmonCMSConfig {
    pub server: String,
    pub api_key: String,
    pub timeout: f64,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct InfluxConfig {
    pub influx_url: String,
    pub influx_database: String,
    pub influx_measurement: String,
    pub influx_user: String,
    pub influx_pass: String,
    pub influx_retention_policy: String,
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
#[serde(rename_all = "kebab-case")]
pub struct MqttBrokerConfig {
    #[serde(default)]
    pub enabled: Option<bool>,
    pub broker: String,
    pub port: Option<u16>,
    #[serde(alias = "base_topic")]
    pub base_topic: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,
    #[serde(alias = "home_assistant_discovery")]
    pub home_assistant_discovery: Option<bool>,
    #[serde(alias = "home_assistant_prefix")]
    pub home_assistant_prefix: Option<String>,
    #[serde(default, alias = "publish_fast_interval_secs")]
    pub publish_fast_interval_secs: Option<u64>,
    #[serde(default, alias = "publish_slow_interval_secs")]
    pub publish_slow_interval_secs: Option<u64>,
    #[serde(default, alias = "publish_heartbeat_secs")]
    pub publish_heartbeat_secs: Option<u64>,
}

impl MqttBrokerConfig {
    pub fn is_enabled(&self) -> bool {
        self.enabled.unwrap_or(true)
    }

    pub fn is_ha_discovery_enabled(&self) -> bool {
        self.home_assistant_discovery.unwrap_or(true)
    }

    pub fn ha_discovery_prefix(&self) -> String {
        self.home_assistant_prefix
            .clone()
            .unwrap_or_else(|| "homeassistant".to_string())
    }

    pub fn publish_fast_interval(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.publish_fast_interval_secs.unwrap_or(2))
    }

    pub fn publish_slow_interval(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.publish_slow_interval_secs.unwrap_or(10))
    }

    pub fn publish_heartbeat(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.publish_heartbeat_secs.unwrap_or(60))
    }
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
#[serde(rename_all = "kebab-case")]
pub struct BatteryControlInverter {
    pub phase: usize,
    #[serde(default, alias = "use_total_power")]
    pub use_total_power: bool,
    #[serde(default, alias = "single_phase_charge_limit")]
    pub single_phase_charge_limit: f64,
    #[serde(default, alias = "single_phase_discharge_limit")]
    pub single_phase_discharge_limit: f64,
    #[serde(alias = "max_charge")]
    pub max_charge: f64,
    #[serde(alias = "max_discharge")]
    pub max_discharge: f64,
    #[serde(default, alias = "grace_capacity")]
    pub grace_capacity: u8,
    #[serde(default, alias = "grace_power_threshold")]
    pub grace_power_threshold: f64,
    #[serde(default, alias = "grace_charge_power")]
    pub grace_charge_power: f64,
    #[serde(default, alias = "control_grid_power")]
    pub control_grid_power: bool,
    #[serde(default, alias = "tickle_remote_control")]
    pub tickle_remote_control: bool,
    #[serde(default, alias = "battery_capacity")]
    pub battery_capacity: Option<f64>,
    #[serde(default, alias = "max_charge_pct")]
    pub max_charge_pct: Option<u8>,
    #[serde(default, alias = "min_charge_pct")]
    pub min_charge_pct: Option<u8>,
    #[serde(default, alias = "no_pv", alias = "no-pv")]
    pub no_pv: Option<bool>,
}

impl BatteryControlInverter {
    pub fn has_battery(&self) -> bool {
        if let Some(cap) = self.battery_capacity {
            if cap <= 0.0 {
                return false;
            }
        }
        if self.max_charge <= 0.0 && self.max_discharge <= 0.0 {
            return false;
        }
        true
    }
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "kebab-case")]
pub struct BatteryControlPeriod {
    pub start: String,
    pub end: String,
    #[serde(alias = "min_charge")]
    pub min_charge: u8,
    #[serde(alias = "grid_charge")]
    pub grid_charge: bool,
    #[serde(alias = "force_discharge")]
    pub force_discharge: Option<f64>,
    #[serde(default)]
    pub grace: bool,
    #[serde(default, alias = "prefer-battery", alias = "prefer_battery")]
    pub prefer_battery: bool,
    #[serde(
        default,
        alias = "min-charge-hysteresis",
        alias = "min_charge_hysteresis"
    )]
    pub min_charge_hysteresis: Option<u8>,
    #[serde(default, alias = "ignore-cost-margin", alias = "ignore_cost_margin")]
    pub ignore_cost_margin: bool,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "kebab-case")]
pub struct TouTariffPeriod {
    pub name: String,
    pub start: String,
    pub end: String,
    pub import_rate: f64,
    pub export_rate: f64,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum TariffConfig {
    #[serde(rename_all = "kebab-case")]
    Flat { import_rate: f64, export_rate: f64 },
    #[serde(rename_all = "kebab-case")]
    Tou { periods: Vec<TouTariffPeriod> },
    #[serde(rename_all = "kebab-case")]
    Amber {
        api_key: String,
        #[serde(default)]
        negative_export_prevent: bool,
        #[serde(default)]
        low_price_charge: bool,
        #[serde(default)]
        low_price_threshold: f64,
        #[serde(default)]
        high_price_discharge: bool,
        #[serde(default)]
        high_price_threshold: f64,
        #[serde(default)]
        high_price_dynamic: bool,
        #[serde(default)]
        high_price_reserve_soc: Option<u8>,
        #[serde(default)]
        high_price_floor: Option<f64>,
        #[serde(default)]
        solar_generation_start: Option<String>,
        api_url: Option<String>,
    },
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
#[serde(rename_all = "kebab-case")]
pub struct DemandConfig {
    pub start: String,
    pub end: String,
    pub rate: f64,
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
#[serde(rename_all = "kebab-case")]
pub struct PvArrayConfig {
    pub name: String,
    #[serde(rename = "capacity-w")]
    pub capacity_w: Option<f64>,
    pub tilt: f64,
    pub azimuth: f64,
    pub brand: Option<String>,
    pub model: Option<String>,
    pub installation_date: Option<String>,
    pub series_modules: Option<u32>,
    pub parallel_strings: Option<u32>,
    pub voc: Option<f64>,
    pub isc: Option<f64>,
    pub vmp: Option<f64>,
    pub imp: Option<f64>,
    pub temp_coeff_isc: Option<f64>,
    pub temp_coeff_voc: Option<f64>,
    pub temp_coeff_pmax: Option<f64>,
}

impl PvArrayConfig {
    pub fn capacity_w(&self) -> f64 {
        if let (Some(series), Some(parallel), Some(vmp), Some(imp)) = (
            self.series_modules,
            self.parallel_strings,
            self.vmp,
            self.imp,
        ) {
            (series as f64) * (parallel as f64) * vmp * imp
        } else {
            self.capacity_w.unwrap_or(0.0)
        }
    }

    pub fn quantity(&self) -> u32 {
        self.series_modules.unwrap_or(0) * self.parallel_strings.unwrap_or(0)
    }
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
#[serde(rename_all = "kebab-case")]
pub struct LocationConfig {
    pub latitude: f64,
    pub longitude: f64,
    #[serde(default)]
    pub arrays: Vec<PvArrayConfig>,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "kebab-case", default)]
pub struct EvolvedHeuristicConfig {
    pub neg_price_threshold: f64,
    pub export_dump_threshold: f64,
    pub dump_reserve_demand: f64,
    pub dump_reserve_normal: f64,
    pub pre_charge_price_threshold: f64,
    pub pre_charge_soc_limit: f64,
    pub pre_charge_start_hour: u32,
    pub use_adaptive_shaving: bool,
    pub adaptive_safety_buffer: f64,
    pub forecast_solar_weight: f64,
    pub tier2_export_dump_threshold: f64,
    pub tier2_dump_reserve: f64,
}

impl Default for EvolvedHeuristicConfig {
    fn default() -> Self {
        EvolvedHeuristicConfig {
            neg_price_threshold: 0.86,
            export_dump_threshold: 53.54,
            dump_reserve_demand: 0.0,
            dump_reserve_normal: 0.88,
            pre_charge_price_threshold: 24.97,
            pre_charge_soc_limit: 0.35,
            pre_charge_start_hour: 4,
            use_adaptive_shaving: true,
            adaptive_safety_buffer: 0.0,
            forecast_solar_weight: 0.0,
            tier2_export_dump_threshold: 1000.0,
            tier2_dump_reserve: 0.0,
        }
    }
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
#[serde(rename_all = "kebab-case")]
pub struct SolaxBatteryControlConfig {
    pub source: Option<String>,
    #[serde(default, alias = "linked_batteries", alias = "linked-batteries")]
    pub linked_batteries: bool,
    pub timezone: Option<String>,
    #[serde(default, alias = "Inverter")]
    pub inverter: HashMap<String, BatteryControlInverter>,
    #[serde(default, alias = "Period")]
    pub period: HashMap<String, BatteryControlPeriod>,
    #[serde(alias = "grid_target")]
    pub grid_target: Option<f64>,
    #[serde(alias = "initial_mode")]
    pub initial_mode: Option<String>,
    pub tariff: Option<TariffConfig>,
    #[serde(default)]
    pub demand: Option<DemandConfig>,
    #[serde(default)]
    pub evolved_heuristic: Option<EvolvedHeuristicConfig>,
    #[serde(default)]
    pub evolved_heuristic_monthly: Option<HashMap<String, EvolvedHeuristicConfig>>,
    #[serde(
        default,
        alias = "min-charge-hysteresis",
        alias = "min_charge_hysteresis"
    )]
    pub min_charge_hysteresis: Option<u8>,
    #[serde(default, alias = "auto-cost-margin", alias = "auto_cost_margin")]
    pub auto_cost_margin: Option<f64>,
    #[serde(default, alias = "cycle-cost-cents", alias = "cycle_cost_cents")]
    pub cycle_cost_cents: Option<f64>,
    #[serde(
        default,
        alias = "forecast-soc-enabled",
        alias = "forecast_soc_enabled"
    )]
    pub forecast_soc_enabled: bool,
    #[serde(
        default,
        alias = "forecast-solar-safety-factor",
        alias = "forecast_solar_safety_factor"
    )]
    pub forecast_solar_safety_factor: Option<f64>,
}

fn default_flush_interval() -> u32 {
    30
}
fn default_retention_days() -> Option<u32> {
    Some(365)
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
#[serde(rename_all = "kebab-case")]
pub struct HistoryConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_flush_interval")]
    pub flush_interval_mins: u32,
    #[serde(default = "default_retention_days")]
    pub retention_days: Option<u32>,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "PascalCase")]
pub struct Config {
    #[serde(rename = "History")]
    pub history: Option<HistoryConfig>,

    #[serde(rename = "Solax-Wifi")]
    pub solax_wifi: Option<SolaxWifiConfig>,

    #[serde(rename = "Solax-Modbus")]
    pub solax_modbus: Option<SolaxModbusConfig>,

    #[serde(rename = "Solax-G4-Modbus")]
    pub solax_g4_modbus: Option<SolaxG4ModbusConfig>,

    #[serde(rename = "Solax-G3-Modbus", alias = "Solax-XHybrid-Modbus")]
    pub solax_g3_modbus: Option<SolaxG3ModbusConfig>,

    #[serde(rename = "Foxess-Modbus", alias = "FoxESS-Modbus")]
    pub foxess_modbus: Option<FoxessModbusConfig>,

    #[serde(rename = "SDM630Modbusv2", alias = "SDM630ModbusV2")]
    pub sdm630_modbus_v2: Option<SerialMeterConfig>,

    #[serde(rename = "DTSU666")]
    pub dtsu666: Option<SerialMeterConfig>,

    #[serde(rename = "MQTTPowerMeter")]
    pub mqtt_power_meter: Option<MQTTPowerMeterConfig>,

    #[serde(rename = "emoncms")]
    pub emoncms: Option<EmonCMSConfig>,

    #[serde(rename = "influx")]
    pub influx: Option<InfluxConfig>,

    #[serde(rename = "MQTT", alias = "mqtt")]
    pub mqtt: Option<MqttBrokerConfig>,

    #[serde(rename = "Solax-BatteryControl")]
    pub battery_control: Option<SolaxBatteryControlConfig>,

    #[serde(rename = "MQTTInverter")]
    pub mqtt_inverter: Option<MQTTInverterConfig>,

    #[serde(rename = "Location")]
    pub location: Option<LocationConfig>,
}

fn check_positive_finite(field: &str, v: f64) -> Result<(), String> {
    if !v.is_finite() || v <= 0.0 {
        return Err(format!("{} must be a finite number > 0 (got {})", field, v));
    }
    Ok(())
}

fn check_non_negative_finite(field: &str, v: f64) -> Result<(), String> {
    if !v.is_finite() || v < 0.0 {
        return Err(format!(
            "{} must be a finite number >= 0 (got {})",
            field, v
        ));
    }
    Ok(())
}

fn check_finite_range(field: &str, v: f64, min: f64, max: f64) -> Result<(), String> {
    if !v.is_finite() || !(min..=max).contains(&v) {
        return Err(format!(
            "{} must be a finite number in {}..={} (got {})",
            field, min, max, v
        ));
    }
    Ok(())
}

fn check_finite(field: &str, v: f64) -> Result<(), String> {
    if !v.is_finite() {
        return Err(format!("{} must be a finite number (got {})", field, v));
    }
    Ok(())
}

fn validate_evolved_heuristic(prefix: &str, h: &EvolvedHeuristicConfig) -> Result<(), String> {
    check_finite(
        &format!("{}.neg_price_threshold", prefix),
        h.neg_price_threshold,
    )?;
    check_finite(
        &format!("{}.export_dump_threshold", prefix),
        h.export_dump_threshold,
    )?;
    check_finite(
        &format!("{}.dump_reserve_demand", prefix),
        h.dump_reserve_demand,
    )?;
    check_finite(
        &format!("{}.dump_reserve_normal", prefix),
        h.dump_reserve_normal,
    )?;
    check_finite(
        &format!("{}.pre_charge_price_threshold", prefix),
        h.pre_charge_price_threshold,
    )?;
    check_finite(
        &format!("{}.pre_charge_soc_limit", prefix),
        h.pre_charge_soc_limit,
    )?;
    check_finite(
        &format!("{}.adaptive_safety_buffer", prefix),
        h.adaptive_safety_buffer,
    )?;
    check_finite(
        &format!("{}.forecast_solar_weight", prefix),
        h.forecast_solar_weight,
    )?;
    check_finite(
        &format!("{}.tier2_export_dump_threshold", prefix),
        h.tier2_export_dump_threshold,
    )?;
    check_finite(
        &format!("{}.tier2_dump_reserve", prefix),
        h.tier2_dump_reserve,
    )?;
    Ok(())
}

impl Config {
    pub fn validate(&self) -> Result<(), Box<dyn std::error::Error>> {
        if let Some(ref c) = self.solax_wifi {
            check_positive_finite("Solax-Wifi.poll_period", c.poll_period)?;
            check_positive_finite("Solax-Wifi.timeout", c.timeout)?;
        }
        if let Some(ref c) = self.solax_modbus {
            check_positive_finite("Solax-Modbus.poll_period", c.poll_period)?;
            check_positive_finite("Solax-Modbus.timeout", c.timeout)?;
        }
        if let Some(ref c) = self.solax_g4_modbus {
            check_positive_finite("Solax-G4-Modbus.poll_period", c.poll_period)?;
            check_positive_finite("Solax-G4-Modbus.timeout", c.timeout)?;
        }
        if let Some(ref c) = self.solax_g3_modbus {
            check_positive_finite("Solax-G3-Modbus.poll_period", c.poll_period)?;
            check_positive_finite("Solax-G3-Modbus.timeout", c.timeout)?;
        }
        if let Some(ref c) = self.foxess_modbus {
            check_positive_finite("Foxess-Modbus.poll_period", c.poll_period)?;
            check_positive_finite("Foxess-Modbus.timeout", c.timeout)?;
        }
        for (name, serial) in [
            ("SDM630Modbusv2", &self.sdm630_modbus_v2),
            ("DTSU666", &self.dtsu666),
        ] {
            if let Some(c) = serial {
                check_positive_finite(&format!("{}.poll_period", name), c.poll_period)?;
                check_positive_finite(&format!("{}.timeout", name), c.timeout)?;
                if let Some(ext) = c.extended_poll_period {
                    check_positive_finite(&format!("{}.extended_poll_period", name), ext)?;
                }
            }
        }
        if let Some(ref c) = self.mqtt_power_meter {
            if let Some(p) = c.poll_period {
                check_positive_finite("MQTTPowerMeter.poll_period", p)?;
            }
            for (name, dev) in &c.meter_devices {
                if let Some(p) = dev.poll_period {
                    check_positive_finite(&format!("MQTTPowerMeter.{}.poll_period", name), p)?;
                }
            }
        }
        if let Some(ref c) = self.emoncms {
            check_positive_finite("emoncms.timeout", c.timeout)?;
        }
        if let Some(ref loc) = self.location {
            check_finite_range("Location.latitude", loc.latitude, -90.0, 90.0)?;
            check_finite_range("Location.longitude", loc.longitude, -180.0, 180.0)?;
            for (idx, arr) in loc.arrays.iter().enumerate() {
                let prefix = format!("Location.arrays[{}]", idx);
                check_finite_range(&format!("{}.tilt", prefix), arr.tilt, 0.0, 90.0)?;
                check_finite_range(&format!("{}.azimuth", prefix), arr.azimuth, 0.0, 360.0)?;
                for (opt_name, opt_val) in [
                    ("capacity-w", arr.capacity_w),
                    ("voc", arr.voc),
                    ("isc", arr.isc),
                    ("vmp", arr.vmp),
                    ("imp", arr.imp),
                ] {
                    if let Some(v) = opt_val {
                        check_non_negative_finite(&format!("{}.{}", prefix, opt_name), v)?;
                    }
                }
                for (opt_name, opt_val) in [
                    ("temp-coeff-isc", arr.temp_coeff_isc),
                    ("temp-coeff-voc", arr.temp_coeff_voc),
                    ("temp-coeff-pmax", arr.temp_coeff_pmax),
                ] {
                    if let Some(v) = opt_val {
                        check_finite(&format!("{}.{}", prefix, opt_name), v)?;
                    }
                }
            }
        }
        if let Some(ref bc) = self.battery_control {
            if let Some(gt) = bc.grid_target {
                check_finite("Solax-BatteryControl.grid_target", gt)?;
            }
            if let Some(acm) = bc.auto_cost_margin {
                check_finite("Solax-BatteryControl.auto_cost_margin", acm)?;
            }
            if let Some(cc) = bc.cycle_cost_cents {
                check_non_negative_finite("Solax-BatteryControl.cycle_cost_cents", cc)?;
            }
            if let Some(sf) = bc.forecast_solar_safety_factor {
                check_finite_range(
                    "Solax-BatteryControl.forecast_solar_safety_factor",
                    sf,
                    0.0,
                    1.5,
                )?;
            }
            for (name, inv) in &bc.inverter {
                let prefix = format!("Solax-BatteryControl.Inverter.{}", name);
                check_non_negative_finite(
                    &format!("{}.single_phase_charge_limit", prefix),
                    inv.single_phase_charge_limit,
                )?;
                check_non_negative_finite(
                    &format!("{}.single_phase_discharge_limit", prefix),
                    inv.single_phase_discharge_limit,
                )?;
                check_non_negative_finite(&format!("{}.max_charge", prefix), inv.max_charge)?;
                check_non_negative_finite(&format!("{}.max_discharge", prefix), inv.max_discharge)?;
                check_non_negative_finite(
                    &format!("{}.grace_power_threshold", prefix),
                    inv.grace_power_threshold,
                )?;
                check_non_negative_finite(
                    &format!("{}.grace_charge_power", prefix),
                    inv.grace_charge_power,
                )?;
                if let Some(cap) = inv.battery_capacity {
                    check_non_negative_finite(&format!("{}.battery_capacity", prefix), cap)?;
                }
            }
            for (name, period) in &bc.period {
                if let Some(fd) = period.force_discharge {
                    check_non_negative_finite(
                        &format!("Solax-BatteryControl.Period.{}.force_discharge", name),
                        fd,
                    )?;
                }
            }
            if let Some(ref tariff) = bc.tariff {
                match tariff {
                    TariffConfig::Flat {
                        import_rate,
                        export_rate,
                    } => {
                        check_finite("Solax-BatteryControl.tariff.import_rate", *import_rate)?;
                        check_finite("Solax-BatteryControl.tariff.export_rate", *export_rate)?;
                    }
                    TariffConfig::Tou { periods } => {
                        for (idx, p) in periods.iter().enumerate() {
                            check_finite(
                                &format!(
                                    "Solax-BatteryControl.tariff.periods[{}].import_rate",
                                    idx
                                ),
                                p.import_rate,
                            )?;
                            check_finite(
                                &format!(
                                    "Solax-BatteryControl.tariff.periods[{}].export_rate",
                                    idx
                                ),
                                p.export_rate,
                            )?;
                        }
                    }
                    TariffConfig::Amber {
                        low_price_threshold,
                        high_price_threshold,
                        high_price_floor,
                        ..
                    } => {
                        check_finite(
                            "Solax-BatteryControl.tariff.low_price_threshold",
                            *low_price_threshold,
                        )?;
                        check_finite(
                            "Solax-BatteryControl.tariff.high_price_threshold",
                            *high_price_threshold,
                        )?;
                        if let Some(floor) = high_price_floor {
                            check_finite("Solax-BatteryControl.tariff.high_price_floor", *floor)?;
                        }
                    }
                }
            }
            if let Some(ref demand) = bc.demand {
                check_non_negative_finite("Solax-BatteryControl.demand.rate", demand.rate)?;
            }
            if let Some(ref eh) = bc.evolved_heuristic {
                validate_evolved_heuristic("Solax-BatteryControl.evolved_heuristic", eh)?;
            }
            if let Some(ref monthly) = bc.evolved_heuristic_monthly {
                for (month, eh) in monthly {
                    validate_evolved_heuristic(
                        &format!("Solax-BatteryControl.evolved_heuristic_monthly.{}", month),
                        eh,
                    )?;
                }
            }
        }
        Ok(())
    }

    pub fn load_from_file<P: AsRef<Path>>(path: P) -> Result<Self, Box<dyn std::error::Error>> {
        let content = fs::read_to_string(path)?;
        let config: Config = toml::from_str(&content)?;
        config.validate()?;
        Ok(config)
    }

    pub fn load_from_db(db_path: &str) -> Result<Self, Box<dyn std::error::Error>> {
        match crate::database::load_config_from_db(db_path) {
            Ok(config) => {
                config.validate()?;
                Ok(config)
            }
            Err(e) => {
                if Path::new("config.toml").exists() {
                    println!("Seeding SQLite database from config.toml...");
                    match Config::load_from_file("config.toml") {
                        Ok(cfg) => {
                            cfg.save_to_db(db_path)?;
                            Ok(cfg)
                        }
                        Err(err) => Err(format!("Failed to load config.toml: {}", err).into()),
                    }
                } else if Path::new("config-sample.toml").exists() {
                    println!("Seeding SQLite database from config-sample.toml...");
                    match Config::load_from_file("config-sample.toml") {
                        Ok(cfg) => {
                            cfg.save_to_db(db_path)?;
                            Ok(cfg)
                        }
                        Err(err) => {
                            Err(format!("Failed to load config-sample.toml: {}", err).into())
                        }
                    }
                } else {
                    Err(e)
                }
            }
        }
    }

    pub fn save_to_db(&self, db_path: &str) -> Result<(), Box<dyn std::error::Error>> {
        crate::database::save_config_to_db(db_path, self)
    }

    pub async fn save_to_db_async(
        &self,
        db_path: &str,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        crate::database::save_config_to_db_async(db_path, self.clone()).await
    }

    pub fn get_configured_battery_inverters(&self) -> Vec<String> {
        let mut list = Vec::new();
        if let Some(ref bc) = self.battery_control {
            for (k, v) in &bc.inverter {
                if v.has_battery() && !list.contains(k) {
                    list.push(k.clone());
                }
            }
        }
        if list.is_empty() {
            if let Some(ref g3) = self.solax_g3_modbus {
                for k in &g3.inverters {
                    if !list.contains(k) {
                        list.push(k.clone());
                    }
                }
            }
            if let Some(ref g4) = self.solax_g4_modbus {
                for k in &g4.inverters {
                    if !list.contains(k) {
                        list.push(k.clone());
                    }
                }
            }
            if let Some(ref mb) = self.solax_modbus {
                for k in &mb.inverters {
                    if !list.contains(k) {
                        list.push(k.clone());
                    }
                }
            }
            if let Some(ref wifi) = self.solax_wifi {
                for k in &wifi.inverters {
                    if !list.contains(k) {
                        list.push(k.clone());
                    }
                }
            }
        }
        list
    }

    pub fn get_configured_inverters(&self) -> Vec<String> {
        let mut list = Vec::new();
        if let Some(ref bc) = self.battery_control {
            for k in bc.inverter.keys() {
                if !list.contains(k) {
                    list.push(k.clone());
                }
            }
        }
        if let Some(ref g3) = self.solax_g3_modbus {
            for k in &g3.inverters {
                if !list.contains(k) {
                    list.push(k.clone());
                }
            }
        }
        if let Some(ref g4) = self.solax_g4_modbus {
            for k in &g4.inverters {
                if !list.contains(k) {
                    list.push(k.clone());
                }
            }
        }
        if let Some(ref mb) = self.solax_modbus {
            for k in &mb.inverters {
                if !list.contains(k) {
                    list.push(k.clone());
                }
            }
        }
        if let Some(ref wifi) = self.solax_wifi {
            for k in &wifi.inverters {
                if !list.contains(k) {
                    list.push(k.clone());
                }
            }
        }
        if let Some(ref mqtt) = self.mqtt_inverter {
            for k in &mqtt.inverters {
                if !list.contains(k) {
                    list.push(k.clone());
                }
            }
        }
        if let Some(ref fox) = self.foxess_modbus {
            for k in &fox.inverters {
                if !list.contains(k) {
                    list.push(k.clone());
                }
            }
        }
        list
    }

    pub fn default_empty() -> Self {
        Config {
            history: None,
            solax_wifi: None,
            solax_modbus: None,
            solax_g4_modbus: None,
            solax_g3_modbus: None,
            foxess_modbus: None,
            sdm630_modbus_v2: None,
            dtsu666: None,
            mqtt_power_meter: None,
            emoncms: None,
            influx: None,
            mqtt: Some(MqttBrokerConfig {
                enabled: Some(true),
                broker: "127.0.0.1".to_string(),
                port: Some(1883),
                base_topic: Some("sensors".to_string()),
                username: None,
                password: None,
                home_assistant_discovery: Some(true),
                home_assistant_prefix: Some("homeassistant".to_string()),
                ..Default::default()
            }),
            battery_control: None,
            mqtt_inverter: None,
            location: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_load_sample_file() {
        let sample_path = "config-sample.toml";
        let config_res = Config::load_from_file(sample_path);
        assert!(
            config_res.is_ok(),
            "Failed to parse config-sample.toml: {:?}",
            config_res.err()
        );
        let config = config_res.unwrap();
        assert!(config.solax_modbus.is_some());
        assert!(config.solax_g3_modbus.is_some());
    }

    #[test]
    fn test_solax_xhybrid_alias() {
        let config_str = r#"
[Solax-XHybrid-Modbus]
poll_period = 1
timeout = 0.5
inverters = ["solax-x1", "solax-x2", "solax-x3"]
"#;
        let config: Config = toml::from_str(config_str).unwrap();
        assert!(config.solax_g3_modbus.is_some());
        let g3 = config.solax_g3_modbus.unwrap();
        assert_eq!(g3.inverters.len(), 3);
    }

    #[test]
    fn test_foxess_modbus_config() {
        let config_str = r#"
[Foxess-Modbus]
poll_period = 2
timeout = 3.0
slave_id = 247
model = "modern"
inverters = ["foxess1"]
hostnames = ["192.168.1.150:502"]
"#;
        let config: Config = toml::from_str(config_str).unwrap();
        assert!(config.foxess_modbus.is_some());
        let fox = config.foxess_modbus.as_ref().unwrap();
        assert_eq!(fox.poll_period, 2.0);
        assert_eq!(fox.timeout, 3.0);
        assert_eq!(fox.slave_id, Some(247));
        assert_eq!(fox.model, Some("modern".to_string()));
        assert_eq!(fox.inverters, vec!["foxess1".to_string()]);
        assert_eq!(fox.hostnames, Some(vec!["192.168.1.150:502".to_string()]));

        // Test inverter list helper
        let mut list = Vec::new();
        if let Some(ref f) = config.foxess_modbus {
            for k in &f.inverters {
                list.push(k.clone());
            }
        }
        assert_eq!(list, vec!["foxess1"]);
    }

    #[test]
    fn test_parse_custom_config() {
        let config_str = r#"
[MQTT]
broker = "127.0.0.1"
port = 1883
base_topic = "sensors"

[Solax-Wifi]
poll_period = 5
timeout = 5
inverters = ["192.168.1.10"]

[emoncms]
server = "http://localhost/emoncms"
api_key = "abcdef"
timeout = 10

[influx]
influx_url = "http://localhost:8086"
influx_database = "db"
influx_measurement = "m"
influx_user = "user"
influx_pass = "pass"
influx_retention_policy = "autogen"
        "#;
        let config: Config = toml::from_str(config_str).unwrap();
        assert!(config.mqtt.is_some());
        let mqtt = config.mqtt.as_ref().unwrap();
        assert!(mqtt.is_ha_discovery_enabled());
        assert_eq!(mqtt.ha_discovery_prefix(), "homeassistant");

        assert!(config.solax_wifi.is_some());
        assert!(config.emoncms.is_some());
        assert!(config.influx.is_some());

        // Test custom HA discovery config
        let custom_mqtt_str = r#"
            broker = "127.0.0.1"
            home-assistant-discovery = false
            home-assistant-prefix = "myha"
        "#;
        let custom_mqtt: MqttBrokerConfig = toml::from_str(custom_mqtt_str).unwrap();
        assert!(!custom_mqtt.is_ha_discovery_enabled());
        assert_eq!(custom_mqtt.ha_discovery_prefix(), "myha");
    }

    #[test]
    fn test_load_python_config() {
        let config_str = r#"
[MQTT]
broker = "127.0.0.1"
port = 1883
base_topic = "sensors"

[Solax-Wifi]
poll_period = 5
timeout = 0.5
inverters = ["192.168.1.10"]

[SDM630ModbusV2]
poll_period = 1
timeout = 0.5
baud = 38400
parity = 'E'
stopbits = 1
ports = ["/dev/ttyUSB0"]

[MQTTPowerMeter]
poll_period = 10
meters = ["Meter1"]

[MQTTPowerMeter.Meter1]
broker = "mqtt.example.com"
port = 1883
topic_total = "sensors/TotalSystemPower"
topic_phase1 = "sensors/Phase1"
topic_phase2 = "sensors/Phase2"
topic_phase3 = "sensors/Phase3"
username = "mqtt_user"
password = "mqtt_password"
poll_period = 10
invert = true

[Solax-BatteryControl]
source = "Meter1"
linked_batteries = true
timezone = "AEDT-10"

[Solax-BatteryControl.Inverter.solax1]
phase = 1
use_total_power = false
single_phase_charge_limit = 1000
single_phase_discharge_limit = 1000
max_charge = 2000
max_discharge = 2000
grace_capacity = 70
grace_power_threshold = 4500
grace_charge_power = 500
control_grid_power = true

[Solax-BatteryControl.Period.MorningPeak]
start = "6:55:00"
end = "9:05:00"
min_charge = 20
grid_charge = false
force_discharge = 2000
grace = false
prefer_battery = false
"#;
        let config_res = toml::from_str::<Config>(config_str);
        assert!(
            config_res.is_ok(),
            "Failed to parse Python-style configuration: {:?}",
            config_res.err()
        );
        let config = config_res.unwrap();

        assert!(config.mqtt.is_some());
        let mqtt = config.mqtt.as_ref().unwrap();
        assert_eq!(mqtt.base_topic, Some("sensors".to_string()));

        assert_eq!(config.solax_wifi.as_ref().unwrap().timeout, 0.5);

        assert!(config.sdm630_modbus_v2.is_some());
        let sdm = config.sdm630_modbus_v2.as_ref().unwrap();
        assert_eq!(sdm.baud, 38400);
        assert_eq!(sdm.ports[0], "/dev/ttyUSB0");
        assert_eq!(sdm.timeout, 0.5);

        assert!(config.mqtt_power_meter.is_some());
        let mqtt_meter = config.mqtt_power_meter.as_ref().unwrap();
        assert_eq!(mqtt_meter.meters[0], "Meter1");
        let meter1 = mqtt_meter.meter_devices.get("Meter1").unwrap();
        assert_eq!(
            meter1.topic_total,
            Some("sensors/TotalSystemPower".to_string())
        );
        assert_eq!(meter1.topic_phase1, Some("sensors/Phase1".to_string()));
        assert_eq!(meter1.invert, Some(true));

        assert!(config.battery_control.is_some());
        let bat = config.battery_control.as_ref().unwrap();
        assert_eq!(bat.source, Some("Meter1".to_string()));
        assert!(bat.linked_batteries);
        assert_eq!(bat.timezone, Some("AEDT-10".to_string()));

        let inv1 = bat.inverter.get("solax1").unwrap();
        assert_eq!(inv1.phase, 1);
        assert!(!inv1.use_total_power);
        assert_eq!(inv1.single_phase_charge_limit, 1000.0);
        assert!(inv1.control_grid_power);

        let period1 = bat.period.get("MorningPeak").unwrap();
        assert_eq!(period1.start, "6:55:00");
        assert_eq!(period1.min_charge, 20);
        assert!(!period1.grid_charge);
    }

    #[test]
    fn test_parse_mqtt_inverter_config() {
        let config_str = r#"
[MQTTInverter]
inverters = ["aurora1"]

[MQTTInverter.aurora1]
broker = "homeautomation.lan"
username = "aurora10k"
password = "somepassword"
topic_pv1_power = "emon/aurora/power_in_1"
topic_pv2_power = "emon/aurora/power_in_2"
topic_pv1_voltage = "emon/aurora/v_in_1"
topic_pv2_voltage = "emon/aurora/v_in_2"
topic_pv1_current = "emon/aurora/i_in_1"
topic_pv2_current = "emon/aurora/i_in_2"
topic_grid_voltage = "emon/aurora/grid_voltage"
topic_grid_current = "emon/aurora/grid_current"
topic_grid_power = "emon/aurora/grid_power"
topic_frequency = "emon/aurora/frequency"
topic_temperature = "emon/aurora/temperature_inverter"
topic_energy_today = "emon/aurora/current_day"
topic_energy_total = "emon/aurora/total"
        "#;
        let config: Config = toml::from_str(config_str).unwrap();
        assert!(config.mqtt_inverter.is_some());
        let mqtt_inverter = config.mqtt_inverter.as_ref().unwrap();
        assert_eq!(mqtt_inverter.inverters[0], "aurora1");
        let aurora1 = mqtt_inverter.inverter_devices.get("aurora1").unwrap();
        assert_eq!(aurora1.broker, Some("homeautomation.lan".to_string()));
        assert_eq!(aurora1.username, Some("aurora10k".to_string()));
        assert_eq!(aurora1.password, Some("somepassword".to_string()));
        assert_eq!(
            aurora1.topic_pv1_power,
            Some("emon/aurora/power_in_1".to_string())
        );
        assert_eq!(
            aurora1.topic_pv2_power,
            Some("emon/aurora/power_in_2".to_string())
        );
        assert_eq!(
            aurora1.topic_pv1_voltage,
            Some("emon/aurora/v_in_1".to_string())
        );
        assert_eq!(
            aurora1.topic_pv2_voltage,
            Some("emon/aurora/v_in_2".to_string())
        );
        assert_eq!(
            aurora1.topic_pv1_current,
            Some("emon/aurora/i_in_1".to_string())
        );
        assert_eq!(
            aurora1.topic_pv2_current,
            Some("emon/aurora/i_in_2".to_string())
        );
        assert_eq!(
            aurora1.topic_grid_voltage,
            Some("emon/aurora/grid_voltage".to_string())
        );
        assert_eq!(
            aurora1.topic_grid_current,
            Some("emon/aurora/grid_current".to_string())
        );
        assert_eq!(
            aurora1.topic_grid_power,
            Some("emon/aurora/grid_power".to_string())
        );
        assert_eq!(
            aurora1.topic_frequency,
            Some("emon/aurora/frequency".to_string())
        );
        assert_eq!(
            aurora1.topic_temperature,
            Some("emon/aurora/temperature_inverter".to_string())
        );
        assert_eq!(
            aurora1.topic_energy_today,
            Some("emon/aurora/current_day".to_string())
        );
        assert_eq!(
            aurora1.topic_energy_total,
            Some("emon/aurora/total".to_string())
        );
    }

    #[test]
    fn test_config_db_operations() {
        let temp_db_path = "config_test_temp.db";
        let _ = std::fs::remove_file(temp_db_path);

        // Load config from DB (seeds from existing config.toml if present)
        let config = Config::load_from_db(temp_db_path).unwrap();

        // Modifying and saving
        let mut modified_config = config;
        modified_config.mqtt = Some(MqttBrokerConfig {
            enabled: Some(true),
            broker: "192.168.1.50".to_string(),
            port: Some(1883),
            base_topic: Some("mytopic".to_string()),
            username: None,
            password: None,
            home_assistant_discovery: Some(false),
            home_assistant_prefix: None,
            ..Default::default()
        });

        modified_config.save_to_db(temp_db_path).unwrap();

        // Load again and verify
        let loaded = Config::load_from_db(temp_db_path).unwrap();
        assert_eq!(loaded.mqtt.as_ref().unwrap().broker, "192.168.1.50");

        let _ = std::fs::remove_file(temp_db_path);
    }

    #[test]
    fn test_malformed_config_parsing() {
        // Test parsing empty config returns default structure or succeeds
        let config_res = toml::from_str::<Config>("");
        assert!(config_res.is_ok());

        // Test parsing syntactically invalid TOML
        let bad_toml = r#"
            [MQTT]
            broker = "127.0.0.1"
            port = "not-a-port" # string type mismatch
        "#;
        let config_res = toml::from_str::<Config>(bad_toml);
        assert!(config_res.is_err());

        // Test loading from a nonexistent file returns error
        let non_existent = "non_existent_file_name_12345.toml";
        let load_res = Config::load_from_file(non_existent);
        assert!(load_res.is_err());
    }

    #[test]
    fn test_invalid_db_fallback() {
        use std::io::Write;
        // Create a corrupted database file filled with random text
        let corrupt_path = "corrupted_test_config.db";
        let mut file = std::fs::File::create(corrupt_path).unwrap();
        file.write_all(b"not a sqlite database file header")
            .unwrap();
        drop(file);

        // Trying to load should fail or fall back (Config::load_from_db returns Result)
        let load_res = Config::load_from_db(corrupt_path);
        assert!(load_res.is_err());

        let _ = std::fs::remove_file(corrupt_path);
    }

    #[test]
    fn test_config_rejects_non_finite_and_invalid_bounds() {
        let mut cfg = Config::default_empty();
        assert!(cfg.validate().is_ok());

        cfg.solax_modbus = Some(SolaxModbusConfig {
            poll_period: f64::NAN,
            timeout: 5.0,
            power_budget_avg_samples: None,
            installer_password: None,
            inverters: vec!["solax1".to_string()],
            hostnames: None,
        });
        assert!(cfg.validate().is_err());

        cfg.solax_modbus.as_mut().unwrap().poll_period = 0.0;
        assert!(cfg.validate().is_err());

        cfg.solax_modbus.as_mut().unwrap().poll_period = 10.0;
        cfg.solax_modbus.as_mut().unwrap().timeout = f64::INFINITY;
        assert!(cfg.validate().is_err());

        cfg.solax_modbus.as_mut().unwrap().timeout = -1.0;
        assert!(cfg.validate().is_err());

        cfg.solax_modbus.as_mut().unwrap().timeout = 5.0;
        assert!(cfg.validate().is_ok());

        cfg.location = Some(LocationConfig {
            latitude: 95.0,
            longitude: 150.0,
            arrays: vec![],
        });
        assert!(cfg.validate().is_err());
    }
}
