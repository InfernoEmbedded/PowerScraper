//! Solar geometry (POA irradiance) and Open-Meteo weather forecast fetcher.

pub fn calculate_solar_position(
    lat: f64,
    lon: f64,
    utc_time: chrono::DateTime<chrono::Utc>,
) -> (f64, f64) {
    use chrono::Datelike;
    use chrono::Timelike;
    let lat_rad = lat.to_radians();
    let d = utc_time.ordinal() as f64;

    // Declination angle delta (radians)
    let delta =
        (23.45_f64.to_radians()) * ((2.0 * std::f64::consts::PI * (284.0 + d) / 365.0).sin());

    // Equation of Time (EoT) in minutes
    let b = (360.0 * (d - 81.0) / 364.0).to_radians();
    let eot = 9.87 * (2.0 * b).sin() - 7.53 * b.cos() - 1.5 * b.sin();

    // Hour of day in UTC
    let utc_hour = utc_time.hour() as f64
        + utc_time.minute() as f64 / 60.0
        + utc_time.second() as f64 / 3600.0;

    // Solar Time in hours (lon / 15.0 converts longitude to hours timezone offset)
    let solar_time = utc_hour + lon / 15.0 + eot / 60.0;

    // Hour Angle H (radians)
    let h = (15.0 * (solar_time - 12.0)).to_radians();

    // Solar Altitude (elevation) alpha (radians)
    let sin_alpha = lat_rad.sin() * delta.sin() + lat_rad.cos() * delta.cos() * h.cos();
    let alpha = sin_alpha.asin();

    // Solar Azimuth theta_s (radians)
    let cos_alpha = alpha.cos();
    let cos_theta_s = if cos_alpha.abs() > 1e-6 {
        ((delta.sin() * lat_rad.cos() - delta.cos() * lat_rad.sin() * h.cos()) / cos_alpha)
            .clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let sin_theta_s = if cos_alpha.abs() > 1e-6 {
        (-delta.cos() * h.sin() / cos_alpha).clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let theta_s = sin_theta_s.atan2(cos_theta_s);

    (alpha, theta_s)
}

pub fn calculate_poa_irradiance(
    dni: f64,
    dhi: f64,
    solar_elevation: f64,
    solar_azimuth: f64,
    tilt_deg: f64,
    azimuth_deg: f64,
) -> f64 {
    if solar_elevation <= 0.0 {
        return 0.0;
    }

    let tilt_rad = tilt_deg.to_radians();
    let azimuth_rad = azimuth_deg.to_radians();

    let cos_incidence = solar_elevation.sin() * tilt_rad.cos()
        + solar_elevation.cos() * tilt_rad.sin() * (solar_azimuth - azimuth_rad).cos();

    let direct_poa = dni * cos_incidence.max(0.0);
    let diffuse_poa = dhi * (1.0 + tilt_rad.cos()) / 2.0;

    direct_poa + diffuse_poa
}

pub async fn run_weather_fetcher_task(
    db_path: String,
    cancel_token: tokio_util::sync::CancellationToken,
) {
    println!("Spawning Weather Forecast Task...");
    let client = reqwest::Client::new();

    // Sleep 5 seconds initially to let startup settle
    tokio::time::sleep(tokio::time::Duration::from_secs(5)).await;

    loop {
        if cancel_token.is_cancelled() {
            break;
        }

        let config = crate::config::Config::load_from_db(&db_path).ok();
        let location_opt = config.and_then(|c| c.location);

        if let Some(loc) = location_opt {
            let lat = loc.latitude;
            let lon = loc.longitude;

            let url = format!(
                "https://api.open-meteo.com/v1/forecast?latitude={}&longitude={}&hourly=direct_normal_irradiance,diffuse_radiation&forecast_days=2&timezone=UTC",
                lat, lon
            );

            println!(
                "Fetching weather forecast from Open-Meteo for lat: {}, lon: {}...",
                lat, lon
            );
            match client.get(&url).send().await {
                Ok(resp) => {
                    #[derive(serde::Deserialize, Debug)]
                    struct OpenMeteoHourly {
                        time: Vec<String>,
                        direct_normal_irradiance: Vec<f64>,
                        diffuse_radiation: Vec<f64>,
                    }
                    #[derive(serde::Deserialize, Debug)]
                    struct OpenMeteoResponse {
                        hourly: OpenMeteoHourly,
                    }

                    match resp.json::<OpenMeteoResponse>().await {
                        Ok(data) => {
                            println!(
                                "Successfully received weather forecast data ({} slots)",
                                data.hourly.time.len()
                            );
                            let mut predictions = Vec::new();
                            for i in 0..data.hourly.time.len() {
                                let t_str = &data.hourly.time[i];
                                let rfc_str = format!("{}:00Z", t_str);
                                if let Ok(utc_dt) = chrono::DateTime::parse_from_rfc3339(&rfc_str) {
                                    let utc_dt = utc_dt.with_timezone(&chrono::Utc);
                                    let (el, az) = calculate_solar_position(lat, lon, utc_dt);

                                    let mut hourly_w = 0.0;
                                    let dni = data.hourly.direct_normal_irradiance[i];
                                    let dhi = data.hourly.diffuse_radiation[i];

                                    for array in &loc.arrays {
                                        let poa = calculate_poa_irradiance(
                                            dni,
                                            dhi,
                                            el,
                                            az,
                                            array.tilt,
                                            array.azimuth,
                                        );
                                        hourly_w += array.capacity_w() * (poa / 1000.0) * 0.85;
                                    }

                                    predictions.push((utc_dt.timestamp(), hourly_w));
                                }
                            }

                            if !cancel_token.is_cancelled() && !predictions.is_empty() {
                                if let Err(e) = crate::database::delete_and_save_solar_forecast(
                                    &db_path,
                                    &predictions,
                                ) {
                                    eprintln!("Failed to save solar forecast: {}", e);
                                } else {
                                    println!(
                                        "Saved {} hourly solar predictions to solar_forecast table.",
                                        predictions.len()
                                    );
                                }
                            }
                        }
                        Err(e) => {
                            eprintln!("Failed to parse weather forecast JSON: {}", e);
                        }
                    }
                }
                Err(e) => {
                    eprintln!("Failed to fetch weather forecast from Open-Meteo: {}", e);
                }
            }
        }

        for _ in 0..720 {
            if cancel_token.is_cancelled() {
                break;
            }
            tokio::time::sleep(tokio::time::Duration::from_secs(5)).await;
        }
    }
}
