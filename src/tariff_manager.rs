use crate::config::{TariffConfig, TouTariffPeriod};
use chrono::{Local, NaiveTime, Timelike};
use std::sync::{Arc, RwLock, RwLockReadGuard, RwLockWriteGuard};

fn read_lock<'a, T>(lock: &'a RwLock<T>, name: &str) -> RwLockReadGuard<'a, T> {
    lock.read().unwrap_or_else(|e| {
        eprintln!("RwLock poisoned on read ({}), recovering inner value", name);
        e.into_inner()
    })
}

fn write_lock<'a, T>(lock: &'a RwLock<T>, name: &str) -> RwLockWriteGuard<'a, T> {
    lock.write().unwrap_or_else(|e| {
        eprintln!(
            "RwLock poisoned on write ({}), recovering inner value",
            name
        );
        e.into_inner()
    })
}
use tokio::time::{Duration, sleep};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Copy, Default)]
pub struct CurrentTariffRates {
    pub import_rate: f64, // cents/kWh
    pub export_rate: f64, // cents/kWh
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
pub struct AmberForecastInterval {
    pub start_time: Option<String>,
    pub end_time: Option<String>,
    pub duration_mins: f64,
    pub export_rate: f64, // cents/kWh
    pub import_rate: f64, // cents/kWh
    pub spike_status: Option<String>,
    pub descriptor: Option<String>,
}

pub struct TariffManager {
    config: Option<TariffConfig>,
    current_rates: Arc<RwLock<CurrentTariffRates>>,
    forecast_intervals: Arc<RwLock<Vec<AmberForecastInterval>>>,
    dynamic_export_threshold: Arc<RwLock<Option<f64>>>,
}

impl TariffManager {
    pub fn new(config: Option<TariffConfig>) -> Self {
        let initial_rates = match &config {
            Some(TariffConfig::Flat {
                import_rate,
                export_rate,
            }) => CurrentTariffRates {
                import_rate: *import_rate,
                export_rate: *export_rate,
            },
            _ => CurrentTariffRates::default(),
        };

        TariffManager {
            config,
            current_rates: Arc::new(RwLock::new(initial_rates)),
            forecast_intervals: Arc::new(RwLock::new(Vec::new())),
            dynamic_export_threshold: Arc::new(RwLock::new(None)),
        }
    }

    pub fn get_current_rates(&self) -> CurrentTariffRates {
        match &self.config {
            Some(TariffConfig::Flat { .. }) => *read_lock(&self.current_rates, "current_rates"),
            Some(TariffConfig::Tou { periods }) => Self::lookup_tou_rate(periods),
            Some(TariffConfig::Amber { .. }) => *read_lock(&self.current_rates, "current_rates"),
            None => CurrentTariffRates::default(),
        }
    }

    pub fn config(&self) -> Option<&TariffConfig> {
        self.config.as_ref()
    }

    pub fn set_current_rates(&self, rates: CurrentTariffRates) {
        let mut r = write_lock(&self.current_rates, "current_rates");
        *r = rates;
    }

    fn lookup_tou_rate(periods: &[TouTariffPeriod]) -> CurrentTariffRates {
        let now_time = Local::now().time();
        let now =
            match NaiveTime::from_hms_opt(now_time.hour(), now_time.minute(), now_time.second()) {
                Some(t) => t,
                None => return CurrentTariffRates::default(),
            };
        Self::lookup_tou_rate_at(periods, now)
    }

    fn lookup_tou_rate_at(periods: &[TouTariffPeriod], now: NaiveTime) -> CurrentTariffRates {
        for period in periods {
            let start = match parse_time(&period.start) {
                Some(t) => t,
                None => continue,
            };
            let end = match parse_time(&period.end) {
                Some(t) => t,
                None => continue,
            };

            let matches = if start < end {
                now >= start && now < end
            } else {
                !(now >= end && now < start)
            };

            if matches {
                return CurrentTariffRates {
                    import_rate: period.import_rate,
                    export_rate: period.export_rate,
                };
            }
        }
        CurrentTariffRates::default()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn calculate_dynamic_threshold(
        forecast: &[AmberForecastInterval],
        battery_kwh: f64,
        current_soc: f64,
        reserve_soc: f64,
        max_discharge_w: f64,
        floor_price: f64,
        solar_cutoff_ts: Option<i64>,
        expected_load_kwh: f64,
    ) -> Option<f64> {
        if battery_kwh <= 0.0 || max_discharge_w <= 0.0 {
            return None;
        }
        let dump_soc_pct = (current_soc - reserve_soc).max(0.0);
        if dump_soc_pct <= 0.5 {
            return None;
        }
        let energy_above_reserve_kwh = (dump_soc_pct / 100.0) * battery_kwh;
        let energy_to_dump_kwh = (energy_above_reserve_kwh - expected_load_kwh.max(0.0)).max(0.0);
        if energy_to_dump_kwh <= 0.05 {
            return None;
        }
        // Account for inverter losses, house load overhead, and 5-minute price volatility within 30-min blocks
        let effective_discharge_kw = (max_discharge_w / 1000.0) * 0.85;
        let needed_mins = (energy_to_dump_kwh / effective_discharge_kw) * 60.0 + 15.0;

        let filtered: Vec<AmberForecastInterval> = if let Some(cutoff) = solar_cutoff_ts {
            forecast
                .iter()
                .filter(|interval| {
                    if let Some(ref st) = interval.start_time {
                        if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(st) {
                            return dt.timestamp() < cutoff;
                        }
                    }
                    true
                })
                .cloned()
                .collect()
        } else {
            forecast.to_vec()
        };

        if filtered.is_empty() {
            return None;
        }

        let mut sorted = filtered;
        sorted.sort_by(|a, b| {
            b.export_rate
                .partial_cmp(&a.export_rate)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        let now_ts = chrono::Utc::now().timestamp();
        let mut accum_mins = 0.0;
        let mut cutoff = floor_price;
        for interval in &sorted {
            let interval_mins =
                if let (Some(st), Some(et)) = (&interval.start_time, &interval.end_time) {
                    if let (Ok(sdt), Ok(edt)) = (
                        chrono::DateTime::parse_from_rfc3339(st),
                        chrono::DateTime::parse_from_rfc3339(et),
                    ) {
                        let s = sdt.timestamp();
                        let e = edt.timestamp();
                        if s <= now_ts && now_ts < e {
                            ((e - now_ts) as f64 / 60.0).clamp(0.0, interval.duration_mins)
                        } else {
                            interval.duration_mins
                        }
                    } else {
                        interval.duration_mins
                    }
                } else {
                    interval.duration_mins
                };
            accum_mins += interval_mins;
            cutoff = interval.export_rate;
            if accum_mins >= needed_mins {
                break;
            }
        }

        Some(cutoff.max(floor_price))
    }

    pub fn get_forecast_peak_export(&self, solar_cutoff_ts: Option<i64>) -> Option<f64> {
        let forecast = read_lock(&self.forecast_intervals, "forecast_intervals");
        forecast
            .iter()
            .filter(|interval| {
                if let Some(cutoff) = solar_cutoff_ts {
                    if let Some(ref st) = interval.start_time {
                        if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(st) {
                            return dt.timestamp() < cutoff;
                        }
                    }
                }
                true
            })
            .map(|i| i.export_rate)
            .filter(|r| r.is_finite())
            .fold(None, |acc: Option<f64>, r| {
                Some(acc.map_or(r, |m| m.max(r)))
            })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_dynamic_threshold(
        &self,
        battery_kwh: f64,
        current_soc: f64,
        reserve_soc: f64,
        max_discharge_w: f64,
        floor_price: f64,
        solar_cutoff_ts: Option<i64>,
        expected_load_kwh: f64,
    ) -> Option<f64> {
        let forecast = read_lock(&self.forecast_intervals, "forecast_intervals").clone();
        let threshold = Self::calculate_dynamic_threshold(
            &forecast,
            battery_kwh,
            current_soc,
            reserve_soc,
            max_discharge_w,
            floor_price,
            solar_cutoff_ts,
            expected_load_kwh,
        );
        let mut dt = write_lock(&self.dynamic_export_threshold, "dynamic_export_threshold");
        *dt = threshold;
        if let Ok(mut status) = crate::web_server::get_system_status().lock() {
            status.dynamic_export_threshold = threshold;
        }
        threshold
    }

    pub fn get_dynamic_export_threshold(&self) -> Option<f64> {
        *read_lock(&self.dynamic_export_threshold, "dynamic_export_threshold")
    }

    pub fn set_forecast_intervals(&self, intervals: Vec<AmberForecastInterval>) {
        let mut f = write_lock(&self.forecast_intervals, "forecast_intervals");
        *f = intervals;
    }

    pub fn get_forecast_intervals(&self) -> Vec<AmberForecastInterval> {
        read_lock(&self.forecast_intervals, "forecast_intervals").clone()
    }

    pub async fn start_background_loop(&self, cancel_token: CancellationToken) {
        if let Some(TariffConfig::Amber {
            api_key, api_url, ..
        }) = &self.config
        {
            let base_url = api_url
                .clone()
                .unwrap_or_else(|| "https://api.amber.com.au".to_string());
            let client = reqwest::Client::new();
            let current_rates_clone = self.current_rates.clone();
            let forecast_intervals_clone = self.forecast_intervals.clone();
            let mut resolved_site_id: Option<String> = None;

            loop {
                if resolved_site_id.is_none() {
                    match Self::fetch_amber_site_id(&client, &base_url, api_key).await {
                        Ok(id) => {
                            println!("Resolved Amber Site ID: {}", id);
                            resolved_site_id = Some(id);
                        }
                        Err(e) => {
                            println!("Error resolving Amber Site ID: {}", e);
                        }
                    }
                }

                if let Some(ref site_id) = resolved_site_id {
                    let url = format!(
                        "{}/v1/sites/{}/prices/current?resolution=5&next=288",
                        base_url.trim_end_matches('/'),
                        site_id
                    );
                    if let Err(e) = Self::fetch_amber_prices(
                        &client,
                        &url,
                        api_key,
                        &current_rates_clone,
                        &forecast_intervals_clone,
                    )
                    .await
                    {
                        println!("Error polling Amber prices: {}", e);
                        // Retain last known price in case of failure
                    }
                }

                tokio::select! {
                    _ = cancel_token.cancelled() => {
                        break;
                    }
                    _ = sleep(Duration::from_secs(60)) => {}
                }
            }
        }
    }

    async fn fetch_amber_site_id(
        client: &reqwest::Client,
        base_url: &str,
        api_key: &str,
    ) -> Result<String, Box<dyn std::error::Error>> {
        #[derive(serde::Deserialize)]
        struct AmberSite {
            id: String,
            status: Option<String>,
        }

        let url = format!("{}/v1/sites", base_url.trim_end_matches('/'));
        let resp = client
            .get(&url)
            .bearer_auth(api_key)
            .header("Accept", "application/json")
            .send()
            .await?;

        if !resp.status().is_success() {
            return Err(format!("HTTP error status: {}", resp.status()).into());
        }

        let sites: Vec<AmberSite> = resp.json().await?;
        let site = sites
            .iter()
            .find(|s| s.status.as_deref() == Some("active"))
            .or_else(|| sites.first())
            .ok_or("No sites found for Amber API key")?;

        Ok(site.id.clone())
    }

    async fn fetch_amber_prices(
        client: &reqwest::Client,
        url: &str,
        api_key: &str,
        current_rates: &Arc<RwLock<CurrentTariffRates>>,
        forecast_intervals: &Arc<RwLock<Vec<AmberForecastInterval>>>,
    ) -> Result<(), Box<dyn std::error::Error>> {
        #[derive(serde::Deserialize, Debug)]
        #[serde(rename_all = "camelCase")]
        struct AmberPrice {
            #[serde(rename = "type")]
            interval_type: Option<String>,
            channel_type: String,
            per_kwh: f64,
            start_time: Option<String>,
            end_time: Option<String>,
            duration: Option<u32>,
            spike_status: Option<String>,
            descriptor: Option<String>,
        }

        let resp = client
            .get(url)
            .bearer_auth(api_key)
            .header("Accept", "application/json")
            .send()
            .await?;

        if !resp.status().is_success() {
            return Err(format!("HTTP error status: {}", resp.status()).into());
        }

        let prices: Vec<AmberPrice> = resp.json().await?;
        let mut import_rate = 0.0;
        let mut export_rate = 0.0;
        let mut new_forecast = Vec::new();

        let has_current_interval = prices
            .iter()
            .any(|p| p.interval_type.as_deref() == Some("CurrentInterval"));
        let mut seen_general = false;
        let mut seen_feedin = false;

        for price in &prices {
            let is_current_type = price.interval_type.as_deref() == Some("CurrentInterval");

            if price.channel_type == "general" {
                let should_set = if has_current_interval {
                    is_current_type
                } else {
                    !seen_general
                };
                if should_set {
                    import_rate = price.per_kwh;
                    seen_general = true;
                }
            } else if price.channel_type == "feedIn" {
                let exp_rate = -price.per_kwh;
                let should_set = if has_current_interval {
                    is_current_type
                } else {
                    !seen_feedin
                };
                if should_set {
                    export_rate = exp_rate;
                    seen_feedin = true;
                }
                new_forecast.push(AmberForecastInterval {
                    start_time: price.start_time.clone(),
                    end_time: price.end_time.clone(),
                    duration_mins: price.duration.unwrap_or(5) as f64,
                    export_rate: exp_rate,
                    import_rate: 0.0,
                    spike_status: price.spike_status.clone(),
                    descriptor: price.descriptor.clone(),
                });
            }
        }

        {
            let mut r = write_lock(current_rates, "current_rates");
            r.import_rate = import_rate;
            r.export_rate = export_rate;
        }
        {
            let mut f = write_lock(forecast_intervals, "forecast_intervals");
            *f = new_forecast;
        }

        println!(
            "Amber prices updated: import = {} c/kWh, export = {} c/kWh",
            import_rate, export_rate
        );
        if let Ok(mut status) = crate::web_server::get_system_status().lock() {
            status.import_price = Some(import_rate);
            status.export_price = Some(export_rate);
        }
        Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_lookup_tou_rate() {
        let periods = vec![
            TouTariffPeriod {
                name: "Peak".to_string(),
                start: "14:00:00".to_string(),
                end: "20:00:00".to_string(),
                import_rate: 35.0,
                export_rate: 10.0,
            },
            TouTariffPeriod {
                name: "Off-Peak".to_string(),
                start: "20:00:00".to_string(),
                end: "14:00:00".to_string(),
                import_rate: 15.0,
                export_rate: 5.0,
            },
        ];

        // Test normal time window
        let test_time = NaiveTime::from_hms_opt(16, 0, 0).unwrap();
        let rates = TariffManager::lookup_tou_rate_at(&periods, test_time);
        assert_eq!(rates.import_rate, 35.0);
        assert_eq!(rates.export_rate, 10.0);

        // Test overnight window
        let test_time_night = NaiveTime::from_hms_opt(22, 0, 0).unwrap();
        let rates_night = TariffManager::lookup_tou_rate_at(&periods, test_time_night);
        assert_eq!(rates_night.import_rate, 15.0);
        assert_eq!(rates_night.export_rate, 5.0);

        // Test verify parse_time helper
        assert_eq!(
            parse_time("14:00:00").unwrap(),
            NaiveTime::from_hms_opt(14, 0, 0).unwrap()
        );
        assert_eq!(
            parse_time("02:00:00 PM").unwrap(),
            NaiveTime::from_hms_opt(14, 0, 0).unwrap()
        );
    }

    #[test]
    fn test_flat_tariff_manager() {
        let config = TariffConfig::Flat {
            import_rate: 28.5,
            export_rate: 10.2,
        };
        let tm = TariffManager::new(Some(config));
        let rates = tm.get_current_rates();
        assert_eq!(rates.import_rate, 28.5);
        assert_eq!(rates.export_rate, 10.2);
    }

    #[test]
    fn test_none_tariff_manager() {
        let tm = TariffManager::new(None);
        let rates = tm.get_current_rates();
        assert_eq!(rates.import_rate, 0.0);
        assert_eq!(rates.export_rate, 0.0);
    }

    #[tokio::test]
    async fn test_background_loop_cancellation() {
        let config = TariffConfig::Amber {
            api_key: "key".to_string(),
            negative_export_prevent: false,
            low_price_charge: false,
            low_price_threshold: 0.0,
            high_price_discharge: false,
            high_price_threshold: 0.0,
            high_price_dynamic: false,
            high_price_reserve_soc: None,
            high_price_floor: None,
            solar_generation_start: None,
            api_url: Some("http://127.0.0.1:9999".to_string()),
        };
        let tm = TariffManager::new(Some(config));
        let cancel_token = CancellationToken::new();
        cancel_token.cancel();

        tm.start_background_loop(cancel_token).await;
    }

    #[tokio::test]
    async fn test_fetch_amber_prices() {
        use tokio::io::AsyncWriteExt;
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        let server_task = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let json_body = r#"[
                {"channelType": "general", "perKwh": 35.4},
                {"channelType": "feedIn", "perKwh": -8.2}
            ]"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                json_body.len(),
                json_body
            );
            stream.write_all(response.as_bytes()).await.unwrap();
        });

        let client = reqwest::Client::new();
        let url = format!(
            "http://127.0.0.1:{}/v1/sites/test-site/prices/current?resolution=5",
            port
        );
        let rates = Arc::new(RwLock::new(CurrentTariffRates::default()));
        let forecast = Arc::new(RwLock::new(Vec::new()));

        TariffManager::fetch_amber_prices(&client, &url, "test-key", &rates, &forecast)
            .await
            .unwrap();

        let current = *rates.read().unwrap();
        assert!((current.import_rate - 35.4).abs() < 1e-5);
        assert!((current.export_rate - 8.2).abs() < 1e-5);
        assert_eq!(forecast.read().unwrap().len(), 1);

        server_task.await.unwrap();
    }

    #[test]
    fn test_calculate_dynamic_threshold() {
        let forecast = vec![
            AmberForecastInterval {
                start_time: None,
                end_time: None,
                duration_mins: 30.0,
                export_rate: 45.0,
                import_rate: 0.0,
                spike_status: None,
                descriptor: None,
            },
            AmberForecastInterval {
                start_time: None,
                end_time: None,
                duration_mins: 30.0,
                export_rate: 35.0,
                import_rate: 0.0,
                spike_status: None,
                descriptor: None,
            },
            AmberForecastInterval {
                start_time: None,
                end_time: None,
                duration_mins: 30.0,
                export_rate: 22.0,
                import_rate: 0.0,
                spike_status: None,
                descriptor: None,
            },
            AmberForecastInterval {
                start_time: None,
                end_time: None,
                duration_mins: 60.0,
                export_rate: 10.0,
                import_rate: 0.0,
                spike_status: None,
                descriptor: None,
            },
        ];

        // Battery: 10 kWh, Current SOC: 90%, Reserve: 50% -> Need to dump 40% * 10 kWh = 4 kWh.
        // At 4000 W (4 kW) with 0.85 effective factor + 15 min buffer:
        // needed_mins = (4 / 3.4) * 60 + 15 = 85.59 mins -> top 3 intervals (90 mins): 45.0, 35.0, 22.0.
        // Cutoff price = 22.0 c/kWh.
        let threshold = TariffManager::calculate_dynamic_threshold(
            &forecast, 10.0,   // 10 kWh
            90.0,   // 90% SOC
            50.0,   // 50% reserve
            4000.0, // 4 kW
            15.0,   // 15 c floor
            None, 0.0,
        );
        assert_eq!(threshold, Some(22.0));

        // When battery SOC is 70% (needs 20% * 10 = 2 kWh -> (2 / 3.4) * 60 + 15 = 50.29 mins):
        // Top 2 intervals (60 mins): 45.0, 35.0 -> Cutoff price should be 35.0!
        let threshold_higher = TariffManager::calculate_dynamic_threshold(
            &forecast, 10.0, 70.0, 50.0, 4000.0, 15.0, None, 0.0,
        );
        assert_eq!(threshold_higher, Some(35.0));

        // When expected overnight household load consumes all excess above reserve -> None
        let threshold_consumed_by_load = TariffManager::calculate_dynamic_threshold(
            &forecast, 10.0, 70.0, 50.0, 4000.0, 15.0, None, 2.0,
        );
        assert_eq!(threshold_consumed_by_load, None);

        // When battery SOC <= reserve SOC (50%), no dump needed -> None
        let threshold_none = TariffManager::calculate_dynamic_threshold(
            &forecast, 10.0, 50.0, 50.0, 4000.0, 15.0, None, 0.0,
        );
        assert_eq!(threshold_none, None);

        // Clamping to floor price: if needed mins reaches into low prices (e.g. 10.0 c), floor clamps it to 15.0 c
        let threshold_floored = TariffManager::calculate_dynamic_threshold(
            &forecast, 10.0, 100.0, 10.0, // 9 kWh = 135 mins at 4kW
            4000.0, 15.0, None, 0.0,
        );
        assert_eq!(threshold_floored, Some(15.0));

        // Test solar_cutoff_ts horizon filtering:
        // Distant high price tomorrow afternoon (timestamp 2000) should be excluded
        // if cutoff is at timestamp 1500 (next solar generation start).
        let forecast_with_times = vec![
            AmberForecastInterval {
                start_time: Some("2026-11-12T10:00:00Z".to_string()), // ts = 1794477600
                end_time: None,
                duration_mins: 30.0,
                export_rate: 25.0,
                import_rate: 0.0,
                spike_status: None,
                descriptor: None,
            },
            AmberForecastInterval {
                start_time: Some("2026-11-13T04:00:00Z".to_string()), // ts = 1794542400 (after sunrise tomorrow)
                end_time: None,
                duration_mins: 30.0,
                export_rate: 80.0, // Distant spike after solar recharges battery
                import_rate: 0.0,
                spike_status: None,
                descriptor: None,
            },
        ];
        // Cutoff set to 2026-11-12T20:00:00Z (ts = 1794513600, before tomorrow 04:00:00Z)
        let cutoff_ts = 1794513600;
        let threshold_filtered = TariffManager::calculate_dynamic_threshold(
            &forecast_with_times,
            10.0,
            70.0,
            50.0,
            4000.0,
            15.0,
            Some(cutoff_ts),
            0.0,
        );
        // The 80c spike is excluded because it's past the solar horizon, leaving 25c as cutoff
        assert_eq!(threshold_filtered, Some(25.0));
    }

    #[test]
    fn test_tariff_manager_extra_coverage() {
        // Test config() getter
        let config = TariffConfig::Flat {
            import_rate: 20.0,
            export_rate: 5.0,
        };
        let tm = TariffManager::new(Some(config.clone()));
        assert!(tm.config().is_some());

        // Test set_current_rates()
        tm.set_current_rates(CurrentTariffRates {
            import_rate: 12.3,
            export_rate: 4.5,
        });
        let current = tm.get_current_rates();
        assert_eq!(current.import_rate, 12.3);
        assert_eq!(current.export_rate, 4.5);

        // Test TOU get_current_rates
        let tou_config = TariffConfig::Tou {
            periods: vec![TouTariffPeriod {
                name: "Always".to_string(),
                start: "00:00:00".to_string(),
                end: "23:59:59".to_string(),
                import_rate: 10.0,
                export_rate: 2.0,
            }],
        };
        let tm_tou = TariffManager::new(Some(tou_config));
        let tou_rates = tm_tou.get_current_rates();
        assert_eq!(tou_rates.import_rate, 10.0);
        assert_eq!(tou_rates.export_rate, 2.0);

        // Test parse_time fallback returns None
        assert!(parse_time("invalid-time-format").is_none());

        // Test lookup_tou_rate_at with invalid start/end parse
        let bad_periods = vec![TouTariffPeriod {
            name: "Bad".to_string(),
            start: "bad_start".to_string(),
            end: "bad_end".to_string(),
            import_rate: 10.0,
            export_rate: 2.0,
        }];
        let bad_rates = TariffManager::lookup_tou_rate_at(
            &bad_periods,
            NaiveTime::from_hms_opt(12, 0, 0).unwrap(),
        );
        assert_eq!(bad_rates.import_rate, 0.0);
    }

    #[tokio::test]
    async fn test_fetch_amber_prices_errors() {
        use tokio::io::AsyncWriteExt;
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        let server_task = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let response = "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            stream.write_all(response.as_bytes()).await.unwrap();
        });

        let client = reqwest::Client::new();
        let url = format!(
            "http://127.0.0.1:{}/v1/sites/test-site/prices/current",
            port
        );
        let rates = Arc::new(RwLock::new(CurrentTariffRates::default()));
        let forecast = Arc::new(RwLock::new(Vec::new()));

        let res =
            TariffManager::fetch_amber_prices(&client, &url, "test-key", &rates, &forecast).await;
        assert!(res.is_err());

        server_task.await.unwrap();
    }

    #[tokio::test]
    async fn test_fetch_amber_site_id() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        let server_task = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf).await;
            let body = r#"[
                {"id": "01OLDINACTIVESITE", "status": "closed"},
                {"id": "01ACTIVESITE12345", "status": "active"}
            ]"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(response.as_bytes()).await.unwrap();
        });

        let client = reqwest::Client::new();
        let base_url = format!("http://127.0.0.1:{}", port);
        let site_id = TariffManager::fetch_amber_site_id(&client, &base_url, "test-key")
            .await
            .unwrap();
        assert_eq!(site_id, "01ACTIVESITE12345");

        server_task.await.unwrap();
    }
}
