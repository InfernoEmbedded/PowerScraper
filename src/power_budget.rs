fn clamp_finite_budget(value: f64, label: &str) -> f64 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        eprintln!("{}: non-finite result ({}), returning 0.0", label, value);
        0.0
    }
}

/// Calculates Power Budget: the amount of power that can be drawn by the household
/// without drawing power from the grid or batteries (discharging).
pub fn calculate_power_budget(total_solar_production: f64, total_consumption: f64) -> f64 {
    if !total_solar_production.is_finite() || !total_consumption.is_finite() {
        eprintln!(
            "calculate_power_budget: non-finite input (solar={}, consumption={}), returning 0.0",
            total_solar_production, total_consumption
        );
        return 0.0;
    }
    clamp_finite_budget(
        total_solar_production - total_consumption,
        "calculate_power_budget",
    )
}

/// Calculates Power Budget with Charging: the amount of power that can be drawn by the household
/// without reducing the amount of power drawn by the batteries for charging.
pub fn calculate_power_budget_with_charging(
    total_solar_production: f64,
    total_charging: f64,
    total_consumption: f64,
) -> f64 {
    if !total_solar_production.is_finite()
        || !total_charging.is_finite()
        || !total_consumption.is_finite()
    {
        eprintln!(
            "calculate_power_budget_with_charging: non-finite input (solar={}, charging={}, consumption={}), returning 0.0",
            total_solar_production, total_charging, total_consumption
        );
        return 0.0;
    }
    clamp_finite_budget(
        total_solar_production - total_charging - total_consumption,
        "calculate_power_budget_with_charging",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_power_budget_normal_and_non_finite() {
        assert_eq!(calculate_power_budget(3000.0, 1200.0), 1800.0);
        assert_eq!(calculate_power_budget(1000.0, 1500.0), 0.0);
        assert_eq!(calculate_power_budget(f64::NAN, 100.0), 0.0);
        assert_eq!(calculate_power_budget(f64::INFINITY, 100.0), 0.0);
        assert_eq!(calculate_power_budget(100.0, f64::NEG_INFINITY), 0.0);

        assert_eq!(
            calculate_power_budget_with_charging(4000.0, 1500.0, 1000.0),
            1500.0
        );
        assert_eq!(
            calculate_power_budget_with_charging(f64::INFINITY, 0.0, 0.0),
            0.0
        );
        assert_eq!(
            calculate_power_budget_with_charging(1000.0, f64::NAN, 100.0),
            0.0
        );
    }
}
