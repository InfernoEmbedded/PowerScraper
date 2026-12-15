use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq)]
pub struct Battery {
    pub name: String,
    pub capacity_wh: f64,
    pub current_soc_pct: f64,
    pub min_soc_pct: f64,
    pub max_soc_pct: f64,
    pub max_charge_power_w: f64,
    pub max_discharge_power_w: f64,
}

#[derive(Debug, Clone)]
pub struct BatteryGroup {
    pub batteries: Vec<Battery>,
}

impl BatteryGroup {
    pub fn new(batteries: Vec<Battery>) -> Self {
        Self { batteries }
    }

    /// Apportions the target power among the batteries in the group.
    /// target_power_w > 0: Discharging.
    /// target_power_w < 0: Charging.
    /// Returns a map of battery names to allocated power in Watts (positive for discharging, negative for charging).
    pub fn apportion_power(&self, target_power_w: f64) -> HashMap<String, f64> {
        let mut allocation = HashMap::new();
        for b in &self.batteries {
            allocation.insert(b.name.clone(), 0.0);
        }

        if target_power_w.abs() < 1e-5 {
            return allocation;
        }

        if target_power_w > 0.0 {
            // Discharging (target_power_w > 0)
            let mut remaining = target_power_w;

            // Map batteries to their available discharge capacity in Wh
            // Filter out batteries that cannot discharge (avail_cap <= 0 or max_discharge_power <= 0)
            let mut active: Vec<(&Battery, f64)> = self
                .batteries
                .iter()
                .map(|b| {
                    let avail_cap =
                        b.capacity_wh * ((b.current_soc_pct - b.min_soc_pct) / 100.0).max(0.0);
                    (b, avail_cap)
                })
                .filter(|(b, avail_cap)| *avail_cap > 1e-5 && b.max_discharge_power_w > 1e-5)
                .collect();

            let mut iterations = 0;
            while remaining > 1e-5 && !active.is_empty() && iterations < 100 {
                iterations += 1;
                let total_cap: f64 = active.iter().map(|(_, cap)| *cap).sum();
                if total_cap < 1e-5 {
                    break;
                }

                let current_step_remaining = remaining;
                let mut next_active = Vec::new();
                let mut progress = false;
                let mut step_allocations = Vec::new();

                for &(b, avail_cap) in &active {
                    let share = current_step_remaining * (avail_cap / total_cap);
                    let current_alloc = allocation.get(&b.name).copied().unwrap_or(0.0);
                    let space = b.max_discharge_power_w - current_alloc;

                    if share >= space {
                        // Hits limit
                        step_allocations.push((b.name.clone(), b.max_discharge_power_w));
                        remaining -= space;
                        if space > 1e-5 {
                            progress = true;
                        }
                    } else {
                        // Doesn't hit limit
                        step_allocations.push((b.name.clone(), current_alloc + share));
                        remaining -= share;
                        next_active.push((b, avail_cap));
                        if share > 1e-5 {
                            progress = true;
                        }
                    }
                }

                for (name, power) in step_allocations {
                    allocation.insert(name, power);
                }

                if !progress {
                    break;
                }
                active = next_active;
            }
        } else {
            // Charging (target_power_w < 0)
            let mut remaining = -target_power_w;

            // Map batteries to their available charge capacity in Wh
            // Filter out batteries that cannot charge (avail_cap <= 0 or max_charge_power <= 0)
            let mut active: Vec<(&Battery, f64)> = self
                .batteries
                .iter()
                .map(|b| {
                    let avail_cap =
                        b.capacity_wh * ((b.max_soc_pct - b.current_soc_pct) / 100.0).max(0.0);
                    (b, avail_cap)
                })
                .filter(|(b, avail_cap)| *avail_cap > 1e-5 && b.max_charge_power_w > 1e-5)
                .collect();

            let mut iterations = 0;
            while remaining > 1e-5 && !active.is_empty() && iterations < 100 {
                iterations += 1;
                let total_cap: f64 = active.iter().map(|(_, cap)| *cap).sum();
                if total_cap < 1e-5 {
                    break;
                }

                let current_step_remaining = remaining;
                let mut next_active = Vec::new();
                let mut progress = false;
                let mut step_allocations = Vec::new();

                for &(b, avail_cap) in &active {
                    let share = current_step_remaining * (avail_cap / total_cap);
                    let current_alloc = -allocation.get(&b.name).copied().unwrap_or(0.0); // positive value
                    let space = b.max_charge_power_w - current_alloc;

                    if share >= space {
                        // Hits limit
                        step_allocations.push((b.name.clone(), -b.max_charge_power_w));
                        remaining -= space;
                        if space > 1e-5 {
                            progress = true;
                        }
                    } else {
                        // Doesn't hit limit
                        step_allocations.push((b.name.clone(), -(current_alloc + share)));
                        remaining -= share;
                        next_active.push((b, avail_cap));
                        if share > 1e-5 {
                            progress = true;
                        }
                    }
                }

                for (name, power) in step_allocations {
                    allocation.insert(name, power);
                }

                if !progress {
                    break;
                }
                active = next_active;
            }
        }

        allocation
    }

    /// Simulates a time step of charging or discharging for all batteries in the group.
    /// allocations: Map of battery names to power in Watts.
    /// duration_hours: Duration of the step in hours.
    /// efficiency: Round-trip/charging/discharging efficiency (e.g. 0.95).
    pub fn step(
        &mut self,
        allocations: &HashMap<String, f64>,
        duration_hours: f64,
        efficiency: f64,
    ) {
        let eff = if efficiency <= 0.0 { 1.0 } else { efficiency };
        for b in &mut self.batteries {
            if b.capacity_wh <= 0.0 {
                continue;
            }
            if let Some(&power_w) = allocations.get(&b.name) {
                if power_w.abs() < 1e-5 {
                    continue;
                }
                if power_w < 0.0 {
                    // Charging
                    let charge_power = -power_w;
                    let added_energy_wh = charge_power * duration_hours * eff;
                    let new_soc_pct = b.current_soc_pct + (added_energy_wh / b.capacity_wh) * 100.0;
                    b.current_soc_pct = new_soc_pct.clamp(0.0, 100.0);
                } else {
                    // Discharging
                    let discharged_energy_wh = (power_w * duration_hours) / eff;
                    let new_soc_pct =
                        b.current_soc_pct - (discharged_energy_wh / b.capacity_wh) * 100.0;
                    b.current_soc_pct = new_soc_pct.clamp(0.0, 100.0);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn calculate_and_constrain(
        &self,
        target_power_w: f64,
        inverter_configs: &std::collections::HashMap<String, crate::config::BatteryControlInverter>,
        inverters_state: &mut std::collections::HashMap<
            String,
            crate::power_manager::InverterState,
        >,
        assist_needed: &mut std::collections::HashMap<String, bool>,
        commanded_powers: &mut std::collections::HashMap<String, i32>,
        _mode: crate::power_manager::PowerManagerMode,
        period: &crate::config::BatteryControlPeriod,
        divider: f64,
        prevent_export: bool,
    ) -> std::collections::HashMap<String, i32> {
        let allocations = self.apportion_power(target_power_w);
        let mut final_commands = std::collections::HashMap::new();

        for (name, mut p) in allocations {
            if let Some(inv_cfg) = inverter_configs.get(&name) {
                let mut state = inverters_state.get(&name).cloned().unwrap_or_default();

                // If telemetry has never been received for this inverter since startup, default to 0 W (0 charge)
                if !state.has_telemetry() {
                    commanded_powers.insert(name.clone(), 0);
                    if let Ok(mut status) = crate::web_server::get_system_status().lock() {
                        let web_inv = status.inverters.entry(name.clone()).or_default();
                        web_inv.requested_power = Some(0);
                        web_inv.command_power = Some(0);
                    }
                    final_commands.insert(name.clone(), 0);
                    continue;
                }

                let soc = state.battery_capacity;

                // Apply individual clamps & constraints
                if p > inv_cfg.max_discharge {
                    p = inv_cfg.max_discharge;
                } else if p < -inv_cfg.max_charge {
                    p = -inv_cfg.max_charge;
                }

                // BMS Throttling & Battery Full Check
                let max_limit = inv_cfg.max_charge_pct.map(|p| p.min(98)).unwrap_or(95);
                let bms_full = state.bms_max_charge_current == Some(0.0);
                let is_full = soc >= max_limit || bms_full;
                if is_full && p < 0.0 {
                    p = 0.0;
                }

                // Grace Period
                let grace =
                    period.grace && inv_cfg.grace_capacity > 0 && inv_cfg.grace_charge_power > 0.0;
                if grace && p < 0.0 && soc > inv_cfg.grace_capacity {
                    let total_pv = state.pv1_power + state.pv2_power;
                    if total_pv < inv_cfg.grace_power_threshold {
                        p = 0.0;
                    } else if p < -inv_cfg.grace_charge_power {
                        p = -inv_cfg.grace_charge_power;
                    }
                }

                // Update assist_needed
                let mut assist = *assist_needed.get(&name).unwrap_or(&false);
                let min_limit = period.min_charge.max(inv_cfg.min_charge_pct.unwrap_or(0));
                if soc <= min_limit && (target_power_w > 0.0 || period.prefer_battery) {
                    assist = true;
                } else {
                    let lower_limit = inv_cfg.single_phase_discharge_limit / divider;
                    let upper_limit = -inv_cfg.single_phase_charge_limit / divider;

                    if assist {
                        if (p >= 0.0 && p < lower_limit) || (p < 0.0 && p > upper_limit) {
                            assist = false;
                        }
                    } else {
                        if p > inv_cfg.single_phase_discharge_limit
                            || p < -inv_cfg.single_phase_charge_limit
                        {
                            assist = true;
                        }
                    }
                }

                if soc > max_limit && p < 0.0 && state.battery_power > (p / 10.0) {
                    assist = true;
                }
                if grace && p < 0.0 && soc > inv_cfg.grace_capacity {
                    let total_pv = state.pv1_power + state.pv2_power;
                    if total_pv < inv_cfg.grace_power_threshold {
                        assist = true;
                    }
                }
                assist_needed.insert(name.clone(), assist);

                // Store command
                let mut command_power = if inv_cfg.control_grid_power {
                    let pv_power = state.pv1_power + state.pv2_power;
                    let config_max_charge = if inv_cfg.max_charge > 0.0 {
                        inv_cfg.max_charge
                    } else {
                        5000.0
                    };

                    // Dynamically calculate effective max charge capacity incorporating real-time BMS limit (BMS Current * Voltage)
                    let effective_max_charge =
                        match (state.bms_max_charge_current, state.battery_voltage) {
                            (Some(i_max), Some(v_bat)) if i_max > 0.0 && v_bat > 0.0 => {
                                config_max_charge.min(i_max * v_bat)
                            }
                            _ => config_max_charge,
                        };
                    let buffer_limit = 0.95 * effective_max_charge;

                    if p < 0.0 {
                        // Charging requested (p < 0, target_charge = -p > 0).
                        // Maximize solar generation by requesting only the net grid draw (target_charge - pv_power).
                        // Apply 95% max charge buffer so (pv_power + grid_draw) <= 0.95 * effective_max_charge,
                        // leaving headroom for increasing solar PV output without triggering SolaX MPPT throttling.
                        let target_charge = -p;
                        let max_grid_draw = (buffer_limit - pv_power).max(0.0);
                        let grid_draw = (target_charge - pv_power).clamp(0.0, max_grid_draw);
                        grid_draw as i32
                    } else if p > 0.0 {
                        // Discharging requested (p > 0).
                        if pv_power >= 50.0 {
                            (-p - pv_power) as i32
                        } else {
                            -p as i32
                        }
                    } else {
                        // Idle (p == 0.0): Drop to Self-Use mode (command_power = 0) so MPPT runs unthrottled.
                        0
                    }
                } else {
                    -p as i32
                };

                // When not drawing down on the battery (p <= 0.0):
                // - If battery is full (soc >= max_limit or BMS max charge current == 0), normally drop inverter into
                //   self-use mode (command_power = 0) so SolaX MPPT runs at full capacity.
                // - When prevent_export is active (negative export price), command 1W in Remote Power Control mode instead of 0
                //   so SolaX charges up to the BMS limit and load-sheds excess PV instead of exporting.
                if p <= 0.0 {
                    if is_full {
                        command_power = if prevent_export && !inv_cfg.no_pv.unwrap_or(false) {
                            1
                        } else {
                            0
                        };
                    } else if prevent_export
                        && !inv_cfg.no_pv.unwrap_or(false)
                        && command_power == 0
                    {
                        command_power = 1;
                    }
                }

                // Save the calculated discharge_power back into the inverter state!
                state.discharge_power = p;
                inverters_state.insert(name.clone(), state);

                commanded_powers.insert(name.clone(), command_power);

                // Update web status
                if let Ok(mut status) = crate::web_server::get_system_status().lock() {
                    let web_inv = status.inverters.entry(name.clone()).or_default();
                    web_inv.requested_power = Some(p as i32);
                    web_inv.command_power = Some(command_power);
                }

                final_commands.insert(name.clone(), command_power);
            }
        }
        final_commands
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn command_inverters(
        &self,
        target_power_w: f64,
        mqtt_client: &rumqttc::AsyncClient,
        base_topic: &str,
        inverter_configs: &std::collections::HashMap<String, crate::config::BatteryControlInverter>,
        inverters_state: &mut std::collections::HashMap<
            String,
            crate::power_manager::InverterState,
        >,
        assist_needed: &mut std::collections::HashMap<String, bool>,
        commanded_powers: &mut std::collections::HashMap<String, i32>,
        last_command_published: &mut std::collections::HashMap<String, (i32, std::time::Instant)>,
        mode: crate::power_manager::PowerManagerMode,
        period: &crate::config::BatteryControlPeriod,
        divider: f64,
        prevent_export: bool,
    ) {
        let commands = self.calculate_and_constrain(
            target_power_w,
            inverter_configs,
            inverters_state,
            assist_needed,
            commanded_powers,
            mode,
            period,
            divider,
            prevent_export,
        );

        let now = std::time::Instant::now();
        let heartbeat = std::time::Duration::from_secs(5);
        for (name, command_power) in commands {
            // Always deliver directly in-process so battery regulation is immune to MQTT outages
            crate::dispatch_manager::send_inverter_charge_command(&name, command_power);

            let should_send = match last_command_published.get(&name) {
                None => true,
                Some(&(prev_power, prev_at)) => {
                    prev_power != command_power
                        || now.saturating_duration_since(prev_at) >= heartbeat
                }
            };
            if should_send {
                last_command_published.insert(name.clone(), (command_power, now));
                let _ = (mqtt_client, base_topic);
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;

    // Helper to generate a typical battery
    fn make_test_battery(name: &str, soc: f64, capacity_wh: f64) -> Battery {
        Battery {
            name: name.to_string(),
            capacity_wh,
            current_soc_pct: soc,
            min_soc_pct: 10.0,
            max_soc_pct: 95.0,
            max_charge_power_w: 2000.0,
            max_discharge_power_w: 2000.0,
        }
    }

    #[test]
    fn test_zero_power_allocation() {
        let group = BatteryGroup::new(vec![
            make_test_battery("A", 50.0, 10000.0),
            make_test_battery("B", 60.0, 10000.0),
        ]);
        let alloc = group.apportion_power(0.0);
        assert_eq!(alloc.len(), 2);
        assert_eq!(*alloc.get("A").unwrap(), 0.0);
        assert_eq!(*alloc.get("B").unwrap(), 0.0);
    }

    #[test]
    fn test_proportional_discharging() {
        // Battery A has: 10000 Wh * (50% - 10%) = 4000 Wh available
        // Battery B has: 10000 Wh * (90% - 10%) = 8000 Wh available
        // Total available capacity = 12000 Wh. Proportions are A: 1/3, B: 2/3.
        let group = BatteryGroup::new(vec![
            make_test_battery("A", 50.0, 10000.0),
            make_test_battery("B", 90.0, 10000.0),
        ]);

        let alloc = group.apportion_power(1500.0);
        assert_eq!(*alloc.get("A").unwrap(), 500.0);
        assert_eq!(*alloc.get("B").unwrap(), 1000.0);
    }

    #[test]
    fn test_discharge_clamping_and_redistribution() {
        // Battery A has: 10000 Wh * (50% - 10%) = 4000 Wh available (max discharge = 600W)
        // Battery B has: 10000 Wh * (90% - 10%) = 8000 Wh available (max discharge = 2000W)
        // Proportions are A: 1/3, B: 2/3.
        // Target: 1500W.
        // Initial share A = 500W, B = 1000W.
        // Since A is capped at 600W, it does not exceed. Let's make target 2100W:
        // Share A = 700W (exceeds its limit of 600W). A is clamped to 600W.
        // The remaining 1500W goes to B. Since 1500W is less than B's max limit of 2000W, B gets 1500W.
        let mut bat_a = make_test_battery("A", 50.0, 10000.0);
        bat_a.max_discharge_power_w = 600.0;
        let mut bat_b = make_test_battery("B", 90.0, 10000.0);
        bat_b.max_discharge_power_w = 2000.0;

        let group = BatteryGroup::new(vec![bat_a, bat_b]);
        let alloc = group.apportion_power(2100.0);
        assert_eq!(*alloc.get("A").unwrap(), 600.0);
        assert_eq!(*alloc.get("B").unwrap(), 1500.0);
    }

    #[test]
    fn test_discharge_with_no_capacity() {
        // Battery A is at min SOC (10%), so 0 Wh available.
        // Battery B is at 50% SOC, so 4000 Wh available.
        // Target: 1000W.
        // B should take the full 1000W, A should get 0W.
        let group = BatteryGroup::new(vec![
            make_test_battery("A", 10.0, 10000.0),
            make_test_battery("B", 50.0, 10000.0),
        ]);
        let alloc = group.apportion_power(1000.0);
        assert_eq!(*alloc.get("A").unwrap(), 0.0);
        assert_eq!(*alloc.get("B").unwrap(), 1000.0);
    }

    #[test]
    fn test_max_group_discharge_exceeded() {
        // Battery A limit is 500W, Battery B limit is 500W.
        // Target: 1500W.
        // Both should clamp to 500W.
        let mut bat_a = make_test_battery("A", 50.0, 10000.0);
        bat_a.max_discharge_power_w = 500.0;
        let mut bat_b = make_test_battery("B", 50.0, 10000.0);
        bat_b.max_discharge_power_w = 500.0;

        let group = BatteryGroup::new(vec![bat_a, bat_b]);
        let alloc = group.apportion_power(1500.0);
        assert_eq!(*alloc.get("A").unwrap(), 500.0);
        assert_eq!(*alloc.get("B").unwrap(), 500.0);
    }

    #[test]
    fn test_proportional_charging() {
        // Battery A has: 10000 Wh * (95% - 85%) = 1000 Wh charge capacity remaining
        // Battery B has: 10000 Wh * (95% - 45%) = 5000 Wh charge capacity remaining
        // Total available charge capacity = 6000 Wh. Proportions A: 1/6, B: 5/6.
        // Target: -1200W (charge 1200W).
        // Allocation: A should get -200W, B should get -1000W.
        let group = BatteryGroup::new(vec![
            make_test_battery("A", 85.0, 10000.0),
            make_test_battery("B", 45.0, 10000.0),
        ]);
        let alloc = group.apportion_power(-1200.0);
        assert_eq!(*alloc.get("A").unwrap(), -200.0);
        assert_eq!(*alloc.get("B").unwrap(), -1000.0);
    }

    #[test]
    fn test_charge_clamping_and_redistribution() {
        // Battery A capacity remaining: 1000 Wh (max charge = 100W)
        // Battery B capacity remaining: 5000 Wh (max charge = 2000W)
        // Proportions A: 1/6, B: 5/6.
        // Target: -1200W.
        // Initial share: A = -200W (exceeds limit 100W). A clamped to -100W.
        // Overage (1100W) goes to B. B gets -1100W.
        let mut bat_a = make_test_battery("A", 85.0, 10000.0);
        bat_a.max_charge_power_w = 100.0;
        let mut bat_b = make_test_battery("B", 45.0, 10000.0);
        bat_b.max_charge_power_w = 2000.0;

        let group = BatteryGroup::new(vec![bat_a, bat_b]);
        let alloc = group.apportion_power(-1200.0);
        assert_eq!(*alloc.get("A").unwrap(), -100.0);
        assert_eq!(*alloc.get("B").unwrap(), -1100.0);
    }

    #[test]
    fn test_charge_with_no_capacity() {
        // Battery A is at max SOC (95%), so 0 Wh charge capacity.
        // Battery B is at 50% SOC, so 4500 Wh charge capacity.
        // Target: -1000W.
        // B should get -1000W, A should get 0W.
        let group = BatteryGroup::new(vec![
            make_test_battery("A", 95.0, 10000.0),
            make_test_battery("B", 50.0, 10000.0),
        ]);
        let alloc = group.apportion_power(-1000.0);
        assert_eq!(*alloc.get("A").unwrap(), 0.0);
        assert_eq!(*alloc.get("B").unwrap(), -1000.0);
    }

    #[test]
    fn test_max_group_charge_exceeded() {
        // Target: -3000W.
        // Limit: A = 1000W, B = 1000W.
        // Both should clamp to -1000W.
        let mut bat_a = make_test_battery("A", 50.0, 10000.0);
        bat_a.max_charge_power_w = 1000.0;
        let mut bat_b = make_test_battery("B", 50.0, 10000.0);
        bat_b.max_charge_power_w = 1000.0;

        let group = BatteryGroup::new(vec![bat_a, bat_b]);
        let alloc = group.apportion_power(-3000.0);
        assert_eq!(*alloc.get("A").unwrap(), -1000.0);
        assert_eq!(*alloc.get("B").unwrap(), -1000.0);
    }

    #[test]
    fn test_simulation_step() {
        let mut group = BatteryGroup::new(vec![
            make_test_battery("A", 50.0, 10000.0),
            make_test_battery("B", 50.0, 10000.0),
        ]);

        let mut allocations = HashMap::new();
        // A charges at 1000W for 1 hour. efficiency 0.95.
        // energy added = 1000W * 1h * 0.95 = 950 Wh.
        // added SOC = (950 / 10000) * 100 = 9.5%. New SOC = 59.5%.
        allocations.insert("A".to_string(), -1000.0);

        // B discharges at 1000W for 1 hour. efficiency 0.95.
        // energy removed = (1000W * 1h) / 0.95 = 1052.63 Wh.
        // removed SOC = (1052.63 / 10000) * 100 = 10.5263%. New SOC = 39.4737%.
        allocations.insert("B".to_string(), 1000.0);

        group.step(&allocations, 1.0, 0.95);

        assert!((group.batteries[0].current_soc_pct - 59.5).abs() < 1e-4);
        assert!((group.batteries[1].current_soc_pct - 39.4737).abs() < 1e-4);
    }

    #[test]
    fn test_step_efficiency_boundary() {
        let mut group = BatteryGroup::new(vec![make_test_battery("A", 50.0, 10000.0)]);
        let mut allocations = HashMap::new();
        allocations.insert("A".to_string(), -1000.0);

        // Efficiency 0.0 or negative should default to 1.0
        group.step(&allocations, 1.0, -0.5);
        assert_eq!(group.batteries[0].current_soc_pct, 60.0);
    }

    #[test]
    fn test_control_grid_power_moderation() {
        let mut bat = make_test_battery("A", 50.0, 10000.0);
        bat.max_charge_power_w = 5000.0;
        let group = BatteryGroup::new(vec![bat]);

        let mut inv_cfg = crate::config::BatteryControlInverter::default();
        inv_cfg.max_charge = 5000.0;
        inv_cfg.max_discharge = 5000.0;
        inv_cfg.control_grid_power = true;

        let mut configs = HashMap::new();
        configs.insert("A".to_string(), inv_cfg);

        let mut states = HashMap::new();
        let mut inv_state = crate::power_manager::InverterState::default();
        inv_state.has_telemetry = true;
        inv_state.battery_capacity = 50;
        inv_state.pv1_power = 2000.0;
        inv_state.measured_power = -2000.0; // exporting 2000W
        inv_state.battery_power = -5000.0; // charging 5000W
        states.insert("A".to_string(), inv_state);

        let mut assist = HashMap::new();
        let mut commanded = HashMap::new();
        let period = crate::config::BatteryControlPeriod {
            start: "00:00:00".to_string(),
            end: "23:59:59".to_string(),
            min_charge: 10,
            grid_charge: false,
            force_discharge: None,
            grace: false,
            prefer_battery: false,
            min_charge_hysteresis: None,
            ignore_cost_margin: false,
        };

        // Target: -5000W (charge 5000W).
        // PV = 2000W, Max Charge = 5000W (95% limit = 4750W).
        // Grid draw = (5000 - 2000).clamp(0, 4750 - 2000) = 2750W.
        let cmds = group.calculate_and_constrain(
            -5000.0,
            &configs,
            &mut states,
            &mut assist,
            &mut commanded,
            crate::power_manager::PowerManagerMode::Auto,
            &period,
            1.0,
            false,
        );

        assert_eq!(*cmds.get("A").unwrap(), 2750);
    }

    #[test]
    fn test_battery_full_drops_to_self_use_mode() {
        let mut bat = make_test_battery("A", 100.0, 10000.0);
        bat.max_charge_power_w = 5000.0;
        bat.max_discharge_power_w = 5000.0;
        let group = BatteryGroup::new(vec![bat]);

        let mut inv_cfg = crate::config::BatteryControlInverter::default();
        inv_cfg.max_charge = 5000.0;
        inv_cfg.max_discharge = 5000.0;
        inv_cfg.control_grid_power = true;
        inv_cfg.max_charge_pct = Some(95);

        let mut configs = HashMap::new();
        configs.insert("A".to_string(), inv_cfg);

        let mut states = HashMap::new();
        let mut inv_state = crate::power_manager::InverterState::default();
        inv_state.has_telemetry = true;
        inv_state.battery_capacity = 100; // Full battery >= max_charge_pct (95)
        inv_state.pv1_power = 6000.0;
        inv_state.measured_power = -5000.0;
        inv_state.battery_power = 0.0;
        states.insert("A".to_string(), inv_state);

        let mut assist = HashMap::new();
        let mut commanded = HashMap::new();
        let period = crate::config::BatteryControlPeriod {
            start: "00:00:00".to_string(),
            end: "23:59:59".to_string(),
            min_charge: 10,
            grid_charge: false,
            force_discharge: None,
            grace: false,
            prefer_battery: false,
            min_charge_hysteresis: None,
            ignore_cost_margin: false,
        };

        // Battery is full (100% >= 95%), command_power = 0 (drop into self-use mode so PV isn't throttled).
        let cmds = group.calculate_and_constrain(
            -2000.0,
            &configs,
            &mut states,
            &mut assist,
            &mut commanded,
            crate::power_manager::PowerManagerMode::Auto,
            &period,
            1.0,
            false,
        );

        assert_eq!(*cmds.get("A").unwrap(), 0);

        // When prevent_export is true and battery is full, command_power = 1 to load-shed PV instead of exporting.
        let cmds_prevent_export = group.calculate_and_constrain(
            -2000.0,
            &configs,
            &mut states,
            &mut assist,
            &mut commanded,
            crate::power_manager::PowerManagerMode::Auto,
            &period,
            1.0,
            true,
        );

        assert_eq!(*cmds_prevent_export.get("A").unwrap(), 1);

        // When ready to draw down on battery again (target: +2000W with 6000W PV), command_power = -2000 - 6000 = -8000.
        let cmds_discharge = group.calculate_and_constrain(
            2000.0,
            &configs,
            &mut states,
            &mut assist,
            &mut commanded,
            crate::power_manager::PowerManagerMode::Auto,
            &period,
            1.0,
            false,
        );

        assert_eq!(*cmds_discharge.get("A").unwrap(), -8000);
    }
}
