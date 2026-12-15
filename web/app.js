let currentConfig = {};
let lastStatusData = null;

function escapeHtml(str) {
    if (str === null || str === undefined) return '';
    return String(str)
        .replace(/&/g, '&amp;')
        .replace(/</g, '&lt;')
        .replace(/>/g, '&gt;')
        .replace(/"/g, '&quot;')
        .replace(/'/g, '&#39;');
}

// Tab Switching
function switchTab(tabId, el, updateUrl = true) {
    if (!tabId) return;

    if (!tabId.startsWith('tab-')) {
        tabId = 'tab-' + tabId;
    }

    const targetTab = document.getElementById(tabId);
    if (!targetTab) return;

    if (!el) {
        el = document.querySelector(`.nav-btn[onclick*="${tabId}"]`);
    }

    document.querySelectorAll('.tab-content').forEach(t => t.classList.remove('active'));
    document.querySelectorAll('.nav-btn').forEach(b => b.classList.remove('active'));

    targetTab.classList.add('active');
    if (el) {
        el.classList.add('active');
        const pageTitle = el.innerText.trim();
        document.getElementById('page-title').innerText = pageTitle === "Dashboard" ? "System Dashboard" : pageTitle;
    }

    if (updateUrl) {
        if (tabId === 'tab-history') {
            updateHistoryUrlHash();
        } else {
            const cleanName = tabId.replace(/^tab-/, '');
            if (window.location.hash !== '#' + cleanName) {
                history.pushState(null, '', '#' + cleanName);
            }
        }
    }

    // Show/hide 'Apply Changes' button based on tabId
    const applyBtn = document.querySelector('.btn-apply');
    if (applyBtn) {
        if (tabId === 'tab-dashboard' || tabId === 'tab-simulation' || tabId === 'tab-about' || tabId === 'tab-tuning' || tabId === 'tab-backup') {
            applyBtn.style.display = 'none';
        } else {
            applyBtn.style.display = 'inline-block';
        }
    }

    if (tabId === 'tab-simulation') {
        if (typeof simChartInstance !== 'undefined' && simChartInstance) simChartInstance.resize();
        if (typeof simDetailChartInstance !== 'undefined' && simDetailChartInstance) simDetailChartInstance.resize();
    }
    if (tabId === 'tab-history') {
        if (typeof fetchAndRenderHistoryCharts === 'function') fetchAndRenderHistoryCharts();
    }
}

function updateHistoryUrlHash() {
    let newHash = '#history';
    if (currentHistoryRange === 'custom' && customHistoryStart && customHistoryEnd) {
        newHash = `#history/custom?start=${customHistoryStart}&end=${customHistoryEnd}`;
    } else if (currentHistoryRange) {
        newHash = `#history/${currentHistoryRange}`;
    }
    if (window.location.hash !== newHash) {
        history.pushState(null, '', newHash);
    }
}

function restoreTabFromUrl() {
    const rawHash = window.location.hash.replace(/^#/, '').trim();
    if (!rawHash) return;

    let [mainPart, queryPart] = rawHash.split('?');
    let parts = mainPart.split('/');
    let tabName = parts[0];
    let subRange = parts[1];

    if (!subRange && queryPart) {
        const params = new URLSearchParams(queryPart);
        if (params.has('range')) subRange = params.get('range');
        if (params.has('period')) subRange = params.get('period');
    }

    let tabId = tabName.startsWith('tab-') ? tabName : 'tab-' + tabName;
    const targetTab = document.getElementById(tabId);
    if (!targetTab) return;

    if (tabId === 'tab-history') {
        if (subRange) {
            if (subRange === 'custom') {
                currentHistoryRange = 'custom';
                if (queryPart) {
                    const params = new URLSearchParams(queryPart);
                    if (params.has('start')) customHistoryStart = parseInt(params.get('start'), 10);
                    if (params.has('end')) customHistoryEnd = parseInt(params.get('end'), 10);
                }
            } else {
                currentHistoryRange = subRange;
            }
        }

        document.querySelectorAll('.history-range-btn').forEach(b => {
            const onclickAttr = b.getAttribute('onclick') || '';
            if (onclickAttr.includes(`'${currentHistoryRange}'`) || onclickAttr.includes(`"${currentHistoryRange}"`)) {
                b.classList.add('active');
            } else {
                b.classList.remove('active');
            }
        });
    }

    switchTab(tabId, null, false);
}

window.addEventListener('hashchange', restoreTabFromUrl);
window.addEventListener('popstate', restoreTabFromUrl);

if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', restoreTabFromUrl);
} else {
    restoreTabFromUrl();
}

function toggleFormSection(sectionId, enabled) {
    const section = document.getElementById(sectionId);
    if (section) {
        const inputs = section.querySelectorAll('input, select, textarea, button');
        inputs.forEach(input => input.disabled = !enabled);
        section.style.opacity = enabled ? '1' : '0.4';
    }
}

// Fetch telemetry and status updates
async function fetchStatus() {
    try {
        const r = await fetch('/api/status');
        if (!r.ok) return;
        const status = await r.json();
        lastStatusData = status;

        // Style and update Current Grid Power
        const mqttCard = document.getElementById('card-mqtt-status');
        if (mqttCard) {
            const mqttOn = status.mqtt_enabled || (currentConfig && currentConfig.MQTT && currentConfig.MQTT.enabled !== false);
            mqttCard.style.display = mqttOn ? 'block' : 'none';
        }
        const mainsEl = document.getElementById('stat-mains');
        const mainsPower = status.meter_power || 0.0;
        const absMainsPower = Math.abs(mainsPower);
        if (mainsPower > 0) {
            mainsEl.innerText = `${absMainsPower.toFixed(0)} W Draw`;
            mainsEl.style.color = 'var(--danger)';
            mainsEl.style.textShadow = '0 0 10px rgba(239, 68, 68, 0.2)';
        } else {
            mainsEl.innerText = `${absMainsPower.toFixed(0)} W Feedin`;
            mainsEl.style.color = 'var(--accent)';
            mainsEl.style.textShadow = '0 0 10px var(--accent-glow)';
        }

        const mainsUpdatedEl = document.getElementById('stat-mains-updated');
        if (mainsUpdatedEl) {
            if (status.meter_last_updated) {
                mainsUpdatedEl.setAttribute('data-timestamp', status.meter_last_updated);
            } else {
                mainsUpdatedEl.removeAttribute('data-timestamp');
                mainsUpdatedEl.innerText = '';
            }
        }

        document.getElementById('stat-mode').innerText = status.active_mode || "Auto";

        if (status.version) {
            const versionEl = document.getElementById('about-version');
            if (versionEl) {
                versionEl.innerText = status.version;
            }
        }

        // Style and update Grid Target card
        const targetEl = document.getElementById('stat-target');
        const targetPower = status.grid_target || 0.0;
        const absTargetPower = Math.abs(targetPower);
        if (targetPower > 0) {
            targetEl.innerText = `${absTargetPower.toFixed(0)} W Draw`;
            targetEl.style.color = 'var(--danger)';
            targetEl.style.textShadow = '0 0 10px rgba(239, 68, 68, 0.2)';
        } else {
            targetEl.innerText = `${absTargetPower.toFixed(0)} W Feedin`;
            targetEl.style.color = 'var(--accent)';
            targetEl.style.textShadow = '0 0 10px var(--accent-glow)';
        }

        // Update instantaneous control UI active states
        document.querySelectorAll('.mode-card').forEach(c => c.classList.remove('active'));
        if (status.active_mode === "Auto") document.getElementById('mode-auto').classList.add('active');
        if (status.active_mode === "ChargeBatteries") document.getElementById('mode-charge').classList.add('active');
        if (status.active_mode === "MaximumFeedin") document.getElementById('mode-feedin').classList.add('active');
        if (status.active_mode === "SmartHeuristic") document.getElementById('mode-smart').classList.add('active');
        if (status.active_mode === "AdaptivePeakShaving") document.getElementById('mode-adaptive').classList.add('active');
        if (status.active_mode === "MpcOptimizer") document.getElementById('mode-mpc').classList.add('active');
        if (status.active_mode === "MpcArbitrage") document.getElementById('mode-mpc-arbitrage').classList.add('active');
        if (status.active_mode === "EvolvedHeuristic") document.getElementById('mode-evolved').classList.add('active');

        // Render inverter lists and calculate total inverter interaction and total solar power
        const list = document.getElementById('dash-inverters-list');
        const keys = Object.keys(status.inverters).sort((a, b) => a.localeCompare(b, undefined, {numeric: true, sensitivity: 'base'}));
        
        let totalInvBatteryPower = 0.0;
        let totalSolarPower = 0.0;
        
        if (keys.length === 0) {
            list.innerHTML = `<div class="inverter-item" style="color: var(--text-muted); text-align: center; grid-template-columns: 1fr;">No inverters connected.</div>`;
        } else {
            list.innerHTML = keys.map(k => {
                const inv = status.inverters[k];
                totalInvBatteryPower += (inv.battery_power || 0.0);
                totalSolarPower += (inv.pv_power || 0.0);

                let batPowerStr = "";
                let batPowerStyle = "";
                const val = inv.battery_power || 0.0;
                const absVal = Math.abs(val);
                if (val < 0) {
                    batPowerStr = `${absVal.toFixed(0)} W Charge`;
                    batPowerStyle = `color: var(--accent); text-shadow: 0 0 8px var(--accent-glow);`;
                } else if (val > 0) {
                    batPowerStr = `${absVal.toFixed(0)} W Discharge`;
                    batPowerStyle = `color: var(--danger); text-shadow: 0 0 8px rgba(239, 68, 68, 0.25);`;
                } else {
                    batPowerStr = `0 W Idle`;
                    batPowerStyle = `color: var(--text-muted);`;
                }

                let reqPowerStr = "";
                let reqPowerStyle = "";
                if (inv.requested_power !== undefined && inv.requested_power !== null) {
                    const reqVal = inv.requested_power;
                    const absReqVal = Math.abs(reqVal);
                    if (reqVal > 0) {
                        reqPowerStr = `${absReqVal.toFixed(0)} W Charge`;
                        reqPowerStyle = `color: var(--accent); text-shadow: 0 0 8px var(--accent-glow);`;
                    } else if (reqVal < 0) {
                        reqPowerStr = `${absReqVal.toFixed(0)} W Discharge`;
                        reqPowerStyle = `color: var(--danger); text-shadow: 0 0 8px rgba(239, 68, 68, 0.25);`;
                    } else {
                        reqPowerStr = `0 W Idle`;
                        reqPowerStyle = `color: var(--text-muted);`;
                    }
                } else {
                    reqPowerStr = `--`;
                    reqPowerStyle = `color: var(--text-muted);`;
                }

                return `
                    <div class="inverter-item">
                        <div>
                            <div class="inverter-field-title">Inverter ID</div>
                            <div class="inverter-field-val">${escapeHtml(k)}</div>
                            <div class="stat-updated inverter-age" data-timestamp="${escapeHtml(inv.last_updated || '')}"></div>
                        </div>
                        <div>
                            <div class="inverter-field-title">Battery Capacity (SOC)</div>
                            <div class="inverter-field-val">${escapeHtml(inv.battery_capacity)} %</div>
                        </div>
                        <div>
                            <div class="inverter-field-title">Requested Charge/Discharge</div>
                            <div class="inverter-field-val" style="${reqPowerStyle}">${reqPowerStr}</div>
                        </div>
                        <div>
                            <div class="inverter-field-title">Charge/Discharge Power</div>
                            <div class="inverter-field-val" style="${batPowerStyle}">${batPowerStr}</div>
                        </div>
                        <div>
                            <div class="inverter-field-title">PV Output Power</div>
                            <div class="inverter-field-val">${escapeHtml(inv.pv_power)} W</div>
                        </div>
                    </div>
                `;
            }).join('');
        }

        // Style and update Total Inverter Grid Interaction card
        const totalInvEl = document.getElementById('stat-total-inverter');
        const absTotalInv = Math.abs(totalInvBatteryPower);
        if (totalInvBatteryPower > 0) {
            // Battery is discharging -> feeding power to the home/grid
            totalInvEl.innerText = `${absTotalInv.toFixed(0)} W Feedin`;
            totalInvEl.style.color = 'var(--accent)';
            totalInvEl.style.textShadow = '0 0 10px var(--accent-glow)';
        } else if (totalInvBatteryPower < 0) {
            // Battery is charging -> drawing power from the home/grid
            totalInvEl.innerText = `${absTotalInv.toFixed(0)} W Draw`;
            totalInvEl.style.color = 'var(--danger)';
            totalInvEl.style.textShadow = '0 0 10px rgba(239, 68, 68, 0.2)';
        } else {
            totalInvEl.innerText = `0 W Idle`;
            totalInvEl.style.color = 'var(--text-muted)';
            totalInvEl.style.textShadow = 'none';
        }

        // Update Total Solar Power card
        const totalSolarEl = document.getElementById('stat-total-solar');
        if (totalSolarEl) {
            totalSolarEl.innerText = `${totalSolarPower.toFixed(0)} W`;
        }

        // Update Usage card
        const usageEl = document.getElementById('stat-usage');
        if (usageEl) {
            const usageVal = status.usage !== undefined && status.usage !== null ? status.usage : 0.0;
            usageEl.innerText = `${usageVal.toFixed(0)} W`;
        }

        // Update Power Budget card
        const budgetEl = document.getElementById('stat-power-budget');
        if (budgetEl) {
            const budgetVal = status.power_budget !== undefined && status.power_budget !== null ? status.power_budget : 0.0;
            budgetEl.innerText = `${budgetVal.toFixed(0)} W`;
            if (budgetVal > 0) {
                budgetEl.style.color = 'var(--accent)';
                budgetEl.style.textShadow = '0 0 10px var(--accent-glow)';
            } else if (budgetVal < 0) {
                budgetEl.style.color = 'var(--danger)';
                budgetEl.style.textShadow = '0 0 10px rgba(239, 68, 68, 0.2)';
            } else {
                budgetEl.style.color = 'var(--text-muted)';
                budgetEl.style.textShadow = 'none';
            }
        }

        // Update Power Budget with charging card
        const budgetChargingEl = document.getElementById('stat-power-budget-with-charging');
        if (budgetChargingEl) {
            const budgetChargingVal = status.power_budget_with_charging !== undefined && status.power_budget_with_charging !== null ? status.power_budget_with_charging : 0.0;
            budgetChargingEl.innerText = `${budgetChargingVal.toFixed(0)} W`;
            if (budgetChargingVal > 0) {
                budgetChargingEl.style.color = 'var(--primary)';
                budgetChargingEl.style.textShadow = '0 0 10px var(--primary-glow)';
            } else {
                budgetChargingEl.style.color = 'var(--text-muted)';
                budgetChargingEl.style.textShadow = 'none';
            }
        }

        const mqttStatusEl = document.getElementById('stat-mqtt-status');
        if (mqttStatusEl) {
            if (status.mqtt_connected) {
                mqttStatusEl.innerText = "Connected";
                mqttStatusEl.style.color = "var(--accent)";
                mqttStatusEl.style.textShadow = "0 0 10px var(--accent-glow)";
            } else {
                mqttStatusEl.innerText = "Disconnected";
                mqttStatusEl.style.color = "var(--danger)";
                mqttStatusEl.style.textShadow = "0 0 10px rgba(239, 68, 68, 0.2)";
            }
        }

        const importPriceEl = document.getElementById('stat-import-price');
        if (importPriceEl) {
            if (status.import_price !== undefined && status.import_price !== null) {
                importPriceEl.innerText = `${status.import_price.toFixed(1)} c/kWh`;
                if (status.price_thresholds) {
                    const t = status.price_thresholds;
                    if (status.import_price >= t.import_70) {
                        importPriceEl.style.color = 'var(--danger)';
                        importPriceEl.style.textShadow = '0 0 10px hsla(350, 80%, 55%, 0.35)';
                    } else if (status.import_price <= t.import_30) {
                        importPriceEl.style.color = 'var(--accent)';
                        importPriceEl.style.textShadow = '0 0 10px var(--accent-glow)';
                    } else {
                        importPriceEl.style.color = 'var(--warning)';
                        importPriceEl.style.textShadow = '0 0 10px hsla(35, 90%, 55%, 0.25)';
                    }
                } else {
                    importPriceEl.style.color = 'var(--primary)';
                    importPriceEl.style.textShadow = '0 0 10px var(--primary-glow)';
                }
            } else {
                importPriceEl.innerText = `-- c/kWh`;
                importPriceEl.style.color = 'var(--primary)';
                importPriceEl.style.textShadow = '0 0 10px var(--primary-glow)';
            }
        }

        const exportPriceEl = document.getElementById('stat-export-price');
        if (exportPriceEl) {
            if (status.export_price !== undefined && status.export_price !== null) {
                const dispPrice = status.export_price;
                exportPriceEl.innerText = `${dispPrice.toFixed(1)} c/kWh`;
                if (status.price_thresholds) {
                    const t = status.price_thresholds;
                    if (status.export_price >= t.export_70) {
                        exportPriceEl.style.color = 'var(--accent)';
                        exportPriceEl.style.textShadow = '0 0 10px var(--accent-glow)';
                    } else if (status.export_price <= t.export_30) {
                        exportPriceEl.style.color = 'var(--danger)';
                        exportPriceEl.style.textShadow = '0 0 10px hsla(350, 80%, 55%, 0.35)';
                    } else {
                        exportPriceEl.style.color = 'var(--warning)';
                        exportPriceEl.style.textShadow = '0 0 10px hsla(35, 90%, 55%, 0.25)';
                    }
                } else {
                    exportPriceEl.style.color = 'var(--primary)';
                    exportPriceEl.style.textShadow = '0 0 10px var(--primary-glow)';
                }
            } else {
                exportPriceEl.innerText = `-- c/kWh`;
                exportPriceEl.style.color = 'var(--primary)';
                exportPriceEl.style.textShadow = '0 0 10px var(--primary-glow)';
            }
        }

        const cutoffCard = document.getElementById('card-dynamic-export-cutoff');
        const cutoffEl = document.getElementById('stat-dynamic-export-cutoff');
        if (cutoffCard && cutoffEl) {
            const isDynamic = currentConfig?.['Solax-BatteryControl']?.tariff?.['high-price-dynamic'] === true;
            if (status.dynamic_export_threshold !== undefined && status.dynamic_export_threshold !== null) {
                cutoffCard.style.display = '';
                cutoffEl.innerText = `${status.dynamic_export_threshold.toFixed(1)} c/kWh`;
                if (status.export_price !== null && status.export_price !== undefined && status.export_price >= status.dynamic_export_threshold) {
                    cutoffEl.style.color = 'var(--accent)';
                    cutoffEl.style.textShadow = '0 0 10px var(--accent-glow)';
                } else {
                    cutoffEl.style.color = 'var(--warning)';
                    cutoffEl.style.textShadow = '0 0 10px hsla(35, 90%, 55%, 0.25)';
                }
            } else if (isDynamic) {
                cutoffCard.style.display = '';
                cutoffEl.innerText = 'At Reserve';
                cutoffEl.style.color = 'var(--text-muted)';
                cutoffEl.style.textShadow = 'none';
            } else {
                cutoffCard.style.display = 'none';
            }
        }

        const batteryCostEl = document.getElementById('stat-battery-cost');
        if (batteryCostEl) {
            if (status.battery_unit_cost !== undefined && status.battery_unit_cost !== null) {
                batteryCostEl.innerText = `${status.battery_unit_cost.toFixed(1)} c/kWh`;
            } else {
                batteryCostEl.innerText = `-- c/kWh`;
            }
        }

        const batteryKwhEl = document.getElementById('stat-battery-kwh');
        if (batteryKwhEl) {
            if (status.battery_kwh !== undefined && status.battery_kwh !== null) {
                batteryKwhEl.innerText = `${status.battery_kwh.toFixed(2)} kWh`;
            } else {
                batteryKwhEl.innerText = `0.0 kWh`;
            }
        }

        const batterySocEl = document.getElementById('stat-battery-soc');
        if (batterySocEl) {
            if (status.battery_soc !== undefined && status.battery_soc !== null) {
                batterySocEl.innerText = `${status.battery_soc.toFixed(0)} %`;
            } else {
                batterySocEl.innerText = `0 %`;
            }
        }

        const traceCard = document.getElementById('card-decision-trace');
        if (traceCard) {
            const trace = status.decision_trace;
            const actionEl = document.getElementById('trace-action');
            const modeEl = document.getElementById('trace-mode');
            const reasonEl = document.getElementById('trace-reason');
            const targetWEl = document.getElementById('trace-target-w');
            const commandedWEl = document.getElementById('trace-commanded-w');
            const pidWEl = document.getElementById('trace-pid-w');
            const minSocEl = document.getElementById('trace-min-soc');
            const forecastKwhEl = document.getElementById('trace-forecast-kwh');
            const cycleCostEl = document.getElementById('trace-cycle-cost');
            const wearSummaryEl = document.getElementById('trace-wear-summary');

            if (trace) {
                const actionStr = trace.action || 'Idle';
                if (actionEl) {
                    actionEl.textContent = actionStr;
                    const lowerAction = actionStr.toLowerCase();
                    if (lowerAction.includes('charge')) {
                        actionEl.style.background = 'rgba(16, 185, 129, 0.15)';
                        actionEl.style.color = 'var(--accent)';
                        actionEl.style.borderColor = 'rgba(16, 185, 129, 0.35)';
                    } else if (lowerAction.includes('discharge') || lowerAction.includes('export') || lowerAction.includes('feedin')) {
                        actionEl.style.background = 'rgba(245, 158, 11, 0.15)';
                        actionEl.style.color = 'var(--warning)';
                        actionEl.style.borderColor = 'rgba(245, 158, 11, 0.35)';
                    } else {
                        actionEl.style.background = 'rgba(56, 189, 248, 0.15)';
                        actionEl.style.color = 'var(--primary)';
                        actionEl.style.borderColor = 'rgba(56, 189, 248, 0.3)';
                    }
                }
                if (modeEl) modeEl.textContent = trace.mode || '--';
                if (reasonEl) reasonEl.textContent = trace.reason || '--';
                if (targetWEl) targetWEl.textContent = `${Number(trace.target_power_w || 0).toFixed(0)} W`;
                if (commandedWEl) commandedWEl.textContent = `${Number(trace.commanded_power_w || 0).toFixed(0)} W`;
                if (pidWEl) pidWEl.textContent = `${Number(trace.pid_output_w || 0).toFixed(0)} W`;
                if (minSocEl) {
                    let socText = `${Number(trace.effective_min_soc_pct || 0).toFixed(1)}%`;
                    if (trace.forecast_adjusted_target_soc !== null && trace.forecast_adjusted_target_soc !== undefined) {
                        socText += ` (Target ${Number(trace.forecast_adjusted_target_soc).toFixed(0)}%)`;
                    }
                    minSocEl.textContent = socText;
                }
                if (forecastKwhEl) forecastKwhEl.textContent = `${Number(trace.solar_forecast_remaining_kwh || 0).toFixed(2)} kWh`;
                if (cycleCostEl) cycleCostEl.textContent = `${Number(trace.cycle_cost_cents || 0).toFixed(1)} c/kWh`;
                if (wearSummaryEl) {
                    wearSummaryEl.textContent = `${Number(trace.battery_throughput_kwh || 0).toFixed(2)} kWh / ${Number(trace.estimated_wear_cost_cents || 0).toFixed(1)} c`;
                }
            } else {
                if (actionEl) {
                    actionEl.textContent = 'Idle';
                    actionEl.style.background = 'rgba(56, 189, 248, 0.15)';
                    actionEl.style.color = 'var(--primary)';
                    actionEl.style.borderColor = 'rgba(56, 189, 248, 0.3)';
                }
                if (modeEl) modeEl.textContent = '--';
                if (reasonEl) reasonEl.textContent = 'Waiting for control cycle...';
                if (targetWEl) targetWEl.textContent = '--';
                if (commandedWEl) commandedWEl.textContent = '--';
                if (pidWEl) pidWEl.textContent = '--';
                if (minSocEl) minSocEl.textContent = '--';
                if (forecastKwhEl) forecastKwhEl.textContent = '--';
                if (cycleCostEl) cycleCostEl.textContent = '--';
                if (wearSummaryEl) wearSummaryEl.textContent = '--';
            }
        }

        // Update calculated battery capacity fields in constraint cards
        document.querySelectorAll('.inverter-constraint-card').forEach(card => {
            const nameEl = card.querySelector('.inv-name');
            if (nameEl) {
                const name = nameEl.value.trim();
                const invStatus = status.inverters && status.inverters[name];
                const calcEl = card.querySelector('.inv-calc-capacity');
                if (calcEl) {
                    if (invStatus && invStatus.calculated_battery_capacity !== undefined && invStatus.calculated_battery_capacity !== null) {
                        calcEl.value = `${invStatus.calculated_battery_capacity.toFixed(2)} kWh`;
                    } else {
                        calcEl.value = "N/A";
                    }
                }
            }
        });

        // Run the counters update immediately to prevent content layout shift / blank age counters
        updateAgeCounters();
    } catch (e) {
        console.error("Failed to fetch live stats", e);
    }
}

function colorScrollbox(val) {
    const num = parseFloat(val) || 0;
    const el = document.getElementById('instant-target-val');
    if (!el) return;
    if (num > 0) {
        el.style.color = 'var(--danger)';
        el.style.borderColor = 'rgba(239, 68, 68, 0.4)';
        el.style.boxShadow = '0 0 10px rgba(239, 68, 68, 0.15)';
    } else if (num < 0) {
        el.style.color = 'var(--accent)';
        el.style.borderColor = 'rgba(16, 185, 129, 0.4)';
        el.style.boxShadow = '0 0 10px rgba(16, 185, 129, 0.15)';
    } else {
        el.style.color = 'var(--text-main)';
        el.style.borderColor = 'var(--border-color)';
        el.style.boxShadow = 'none';
    }
}

// Live Target slider updates
function updateTargetText(val) {
    document.getElementById('instant-target-slider').value = val;
    document.getElementById('instant-target-val').value = val;
    colorScrollbox(val);
}

async function setInstantMode(mode) {
    try {
        // To apply instant mode, we modify the active config's initial-mode and save
        const newCfg = JSON.parse(JSON.stringify(currentConfig));
        if (!newCfg["Solax-BatteryControl"]) newCfg["Solax-BatteryControl"] = {};
        newCfg["Solax-BatteryControl"]["initial-mode"] = mode;
        
        const resp = await fetch('/api/config', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify(newCfg)
        });
        if (resp.ok) {
            currentConfig = newCfg;
            fetchStatus();
        }
    } catch(e) {
        console.error("Failed to change mode", e);
    }
}

async function applyInstantTarget() {
    const targetVal = parseFloat(document.getElementById('instant-target-val').value);
    if (isNaN(targetVal)) return;
    try {
        const newCfg = JSON.parse(JSON.stringify(currentConfig));
        if (!newCfg["Solax-BatteryControl"]) newCfg["Solax-BatteryControl"] = {};
        newCfg["Solax-BatteryControl"]["grid-target"] = targetVal;
        
        const resp = await fetch('/api/config', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify(newCfg)
        });
        if (resp.ok) {
            currentConfig = newCfg;
            fetchStatus();
        }
    } catch(e) {
        console.error("Failed to set target", e);
    }
}

// Modal & Dynamic Driver Card Helpers
function showAddDriverModal() {
    document.getElementById('add-driver-modal').style.display = 'flex';
}

function closeAddDriverModal() {
    document.getElementById('add-driver-modal').style.display = 'none';
}

function addDriverFromModal() {
    const type = document.getElementById('new-driver-type').value;
    renderDriverCard(type);
    closeAddDriverModal();
}

function renderDriverCard(type, data = {}) {
    const container = document.getElementById('drivers-list-container');
    const card = document.createElement('div');
    card.className = 'glass-card driver-card';
    card.setAttribute('data-driver-type', type);

    let content = '';
    if (type === 'Solax-Wifi') {
        const host = data.inverter || '';
        const poll = data.poll_period !== undefined ? data.poll_period : 10;
        const timeout = data.timeout !== undefined ? data.timeout : 5;
        content = `
            <div class="card-title">
                <span>SolaX Wi-Fi HTTP API</span>
                <button class="delete-btn" onclick="this.closest('.driver-card').remove()">Remove</button>
            </div>
            <div class="form-row">
                <div class="form-group">
                    <label>Inverter IP / Hostname<span class="tooltip-icon" data-tooltip="Network IP address or hostname of the SolaX Wi-Fi pocket dongle (e.g. 192.168.1.10).">?</span></label>
                    <input type="text" class="driver-wifi-host" value="${escapeHtml(host)}" placeholder="e.g. 192.168.1.10">
                </div>
                <div class="form-group">
                    <label>Poll Period (s)<span class="tooltip-icon" data-tooltip="Interval in seconds between HTTP telemetry polling queries.">?</span></label>
                    <input type="number" class="driver-wifi-poll" value="${escapeHtml(poll)}">
                </div>
                <div class="form-group">
                    <label>Timeout (s)<span class="tooltip-icon" data-tooltip="Network HTTP connection and response timeout limit in seconds.">?</span></label>
                    <input type="number" step="0.1" class="driver-wifi-timeout" value="${escapeHtml(timeout)}">
                </div>
            </div>
        `;
    } else if (type === 'Solax-Modbus') {
        const name = data.inverter || 'solax-modbus';
        const host = data.hostname || '';
        const poll = data.poll_period !== undefined ? data.poll_period : 10;
        const timeout = data.timeout !== undefined ? data.timeout : 5;
        const pwd = data.password !== undefined ? data.password : '';
        const avg = data.power_budget_avg_samples !== undefined ? data.power_budget_avg_samples : 30;
        content = `
            <div class="card-title">
                <span>SolaX Modbus TCP (Standard)</span>
                <button class="delete-btn" onclick="this.closest('.driver-card').remove()">Remove</button>
            </div>
            <div class="form-row">
                <div class="form-group">
                    <label>Inverter Name (Identifier)<span class="tooltip-icon" data-tooltip="Unique name identifier assigned to this inverter instance.">?</span></label>
                    <input type="text" class="driver-modbus-name" value="${escapeHtml(name)}" placeholder="e.g. solax-modbus">
                </div>
                <div class="form-group">
                    <label>Inverter Host / IP (with optional port)<span class="tooltip-icon" data-tooltip="IP address and Modbus TCP port of the inverter gateway (e.g. 192.168.1.11:502).">?</span></label>
                    <input type="text" class="driver-modbus-host" value="${escapeHtml(host)}" placeholder="e.g. 192.168.1.11:502">
                </div>
                <div class="form-group">
                    <label>Poll Period (s)<span class="tooltip-icon" data-tooltip="Modbus polling interval in seconds between register queries.">?</span></label>
                    <input type="number" class="driver-modbus-poll" value="${escapeHtml(poll)}">
                </div>
            </div>
            <div class="form-row">
                <div class="form-group">
                    <label>Timeout (s)<span class="tooltip-icon" data-tooltip="Modbus TCP socket request timeout limit in seconds.">?</span></label>
                    <input type="number" step="0.1" class="driver-modbus-timeout" value="${escapeHtml(timeout)}">
                </div>
                <div class="form-group">
                    <label>Installer Password<span class="tooltip-icon" data-tooltip="Numeric PIN/password required to unlock remote inverter control writes.">?</span></label>
                    <input type="number" class="driver-modbus-password" value="${escapeHtml(pwd)}" placeholder="Optional">
                </div>
                <div class="form-group">
                    <label>Power Budget Avg Samples<span class="tooltip-icon" data-tooltip="Rolling sample count used for power budget smoothing filter.">?</span></label>
                    <input type="number" class="driver-modbus-avg" value="${escapeHtml(avg)}">
                </div>
            </div>
        `;
    } else if (type === 'Solax-G3-Modbus' || type === 'Solax-G4-Modbus') {
        const title = type === 'Solax-G3-Modbus' ? 'SolaX Generation 3 Modbus TCP' : 'SolaX Generation 4 Modbus TCP';
        const defaultPrefix = type === 'Solax-G3-Modbus' ? 'solax-g3' : 'solax-g4';
        const name = data.inverter || defaultPrefix;
        const host = data.hostname || '';
        const poll = data.poll_period !== undefined ? data.poll_period : 1;
        const timeout = data.timeout !== undefined ? data.timeout : 5;
        const pwd = data.password !== undefined ? data.password : '';
        const avg = data.power_budget_avg_samples !== undefined ? data.power_budget_avg_samples : 30;
        content = `
            <div class="card-title">
                <span>${title}</span>
                <button class="delete-btn" onclick="this.closest('.driver-card').remove()">Remove</button>
            </div>
            <div class="form-row">
                <div class="form-group">
                    <label>Inverter Name (Identifier)<span class="tooltip-icon" data-tooltip="Unique name identifier assigned to this Gen 3 / Gen 4 inverter.">?</span></label>
                    <input type="text" class="driver-g3g4-name" value="${escapeHtml(name)}" placeholder="e.g. ${defaultPrefix}">
                </div>
                <div class="form-group">
                    <label>Inverter Host / IP (with optional port)<span class="tooltip-icon" data-tooltip="IP address and Modbus TCP port (e.g. 192.168.1.11:502).">?</span></label>
                    <input type="text" class="driver-g3g4-host" value="${escapeHtml(host)}" placeholder="e.g. 192.168.1.11:502">
                </div>
                <div class="form-group">
                    <label>Poll Period (s)<span class="tooltip-icon" data-tooltip="Polling interval in seconds between telemetry register reads.">?</span></label>
                    <input type="number" class="driver-g3g4-poll" value="${escapeHtml(poll)}">
                </div>
            </div>
            <div class="form-row">
                <div class="form-group">
                    <label>Timeout (s)<span class="tooltip-icon" data-tooltip="Modbus socket connection and read timeout limit in seconds.">?</span></label>
                    <input type="number" step="0.1" class="driver-g3g4-timeout" value="${escapeHtml(timeout)}">
                </div>
                <div class="form-group">
                    <label>Installer Password<span class="tooltip-icon" data-tooltip="Numeric PIN required to unlock advanced mode write commands.">?</span></label>
                    <input type="number" class="driver-g3g4-password" value="${escapeHtml(pwd)}" placeholder="Optional">
                </div>
                <div class="form-group">
                    <label>Power Budget Avg Samples<span class="tooltip-icon" data-tooltip="Rolling sample count for power budget smoothing filter.">?</span></label>
                    <input type="number" class="driver-g3g4-avg" value="${escapeHtml(avg)}">
                </div>
            </div>
        `;
    } else if (type === 'SDM630Modbusv2') {
        const port = data.port || '';
        const poll = data.poll_period !== undefined ? data.poll_period : 1;
        const extPoll = data.extended_poll_period !== undefined ? data.extended_poll_period : (data["extended-poll-period"] !== undefined ? data["extended-poll-period"] : 60);
        const timeout = data.timeout !== undefined ? data.timeout : 1;
        const baud = data.baud !== undefined ? data.baud : 38400;
        const parity = data.parity || 'E';
        const stop = data.stopbits !== undefined ? data.stopbits : 1;
        content = `
            <div class="card-title">
                <span>Eastron SDM630 Serial Meter</span>
                <button class="delete-btn" onclick="this.closest('.driver-card').remove()">Remove</button>
            </div>
            <div class="form-row">
                <div class="form-group">
                    <label>Serial Port Path<span class="tooltip-icon" data-tooltip="Linux serial device path connected to RS485 adapter (e.g. /dev/ttyUSB0).">?</span></label>
                    <input type="text" class="driver-sdm-port" value="${escapeHtml(port)}" placeholder="e.g. /dev/ttyUSB0">
                </div>
                <div class="form-group">
                    <label>Poll Period (s)<span class="tooltip-icon" data-tooltip="Polling interval in seconds between critical SDM630 register queries (grid active power, volts, currents).">?</span></label>
                    <input type="number" class="driver-sdm-poll" value="${escapeHtml(poll)}">
                </div>
                <div class="form-group">
                    <label>Extended Poll Period (s)<span class="tooltip-icon" data-tooltip="Interval in seconds for polling non-critical extended registers (THD harmonics, Line-to-Line volts, per-phase energy).">?</span></label>
                    <input type="number" class="driver-sdm-ext-poll" value="${escapeHtml(extPoll)}">
                </div>
                <div class="form-group">
                    <label>Timeout (s)<span class="tooltip-icon" data-tooltip="RS485 serial read timeout in seconds per request.">?</span></label>
                    <input type="number" step="0.1" class="driver-sdm-timeout" value="${escapeHtml(timeout)}">
                </div>
            </div>
            <div class="form-row">
                <div class="form-group">
                    <label>Baud Rate<span class="tooltip-icon" data-tooltip="Serial port speed rate (e.g. 9600, 19200, 38400).">?</span></label>
                    <input type="number" class="driver-sdm-baud" value="${escapeHtml(baud)}">
                </div>
                <div class="form-group">
                    <label>Parity<span class="tooltip-icon" data-tooltip="Serial line parity bit framing (None, Even, or Odd).">?</span></label>
                    <select class="driver-sdm-parity">
                        <option value="N" ${parity === 'N' ? 'selected' : ''}>None</option>
                        <option value="E" ${parity === 'E' ? 'selected' : ''}>Even</option>
                        <option value="O" ${parity === 'O' ? 'selected' : ''}>Odd</option>
                    </select>
                </div>
                <div class="form-group">
                    <label>Stop Bits<span class="tooltip-icon" data-tooltip="Serial line stop bit count (1 or 2).">?</span></label>
                    <input type="number" class="driver-sdm-stop" value="${escapeHtml(stop)}">
                </div>
                <div class="form-group">
                    <label>Watchdog Timeout (s)<span class="tooltip-icon" data-tooltip="Serial silence timeout in seconds before restarting connection.">?</span></label>
                    <input type="number" class="driver-sdm-watchdog" value="${escapeHtml(data.watchdog_timeout || '')}" placeholder="Default 180">
                </div>
            </div>
        `;
    } else if (type === 'DTSU666') {
        const port = data.port || '';
        const poll = data.poll_period !== undefined ? data.poll_period : 1;
        const timeout = data.timeout !== undefined ? data.timeout : 1;
        const baud = data.baud !== undefined ? data.baud : 9600;
        const parity = data.parity || 'N';
        const stop = data.stopbits !== undefined ? data.stopbits : 1;
        content = `
            <div class="card-title">
                <span>Chint DTSU666 Serial Meter</span>
                <button class="delete-btn" onclick="this.closest('.driver-card').remove()">Remove</button>
            </div>
            <div class="form-row">
                <div class="form-group">
                    <label>Serial Port Path<span class="tooltip-icon" data-tooltip="Linux serial device path connected to DTSU666 meter (e.g. /dev/ttyUSB0).">?</span></label>
                    <input type="text" class="driver-dtsu-port" value="${escapeHtml(port)}" placeholder="e.g. /dev/ttyUSB0">
                </div>
                <div class="form-group">
                    <label>Poll Period (s)<span class="tooltip-icon" data-tooltip="Polling interval in seconds between DTSU666 telemetry reads.">?</span></label>
                    <input type="number" class="driver-dtsu-poll" value="${escapeHtml(poll)}">
                </div>
                <div class="form-group">
                    <label>Timeout (s)<span class="tooltip-icon" data-tooltip="Serial request timeout limit in seconds.">?</span></label>
                    <input type="number" step="0.1" class="driver-dtsu-timeout" value="${escapeHtml(timeout)}">
                </div>
            </div>
            <div class="form-row">
                <div class="form-group">
                    <label>Baud Rate<span class="tooltip-icon" data-tooltip="Serial communication speed (typically 9600 for DTSU666).">?</span></label>
                    <input type="number" class="driver-dtsu-baud" value="${escapeHtml(baud)}">
                </div>
                <div class="form-group">
                    <label>Parity<span class="tooltip-icon" data-tooltip="Serial framing parity bit (None, Even, or Odd).">?</span></label>
                    <select class="driver-dtsu-parity">
                        <option value="N" ${parity === 'N' ? 'selected' : ''}>None</option>
                        <option value="E" ${parity === 'E' ? 'selected' : ''}>Even</option>
                        <option value="O" ${parity === 'O' ? 'selected' : ''}>Odd</option>
                    </select>
                </div>
                <div class="form-group">
                    <label>Stop Bits<span class="tooltip-icon" data-tooltip="Serial stop bit count (1 or 2).">?</span></label>
                    <input type="number" class="driver-dtsu-stop" value="${escapeHtml(stop)}">
                </div>
                <div class="form-group">
                    <label>Watchdog Timeout (s)<span class="tooltip-icon" data-tooltip="Inactivity silence timeout before triggering connection reset.">?</span></label>
                    <input type="number" class="driver-dtsu-watchdog" value="${escapeHtml(data.watchdog_timeout || '')}" placeholder="Default 180">
                </div>
            </div>
        `;
    } else if (type === 'MQTTPowerMeter') {
        const name = data.meter_name || 'MainsMeter';
        const poll = data.poll_period !== undefined ? data.poll_period : 10;
        const broker = data.broker || '';
        const port = data.port !== undefined ? data.port : 1883;
        const user = data.username || '';
        const pass = data.password || '';
        const topicTotal = data.topic_total || '';
        const topicP1 = data.topic_phase1 || '';
        const topicP2 = data.topic_phase2 || '';
        const topicP3 = data.topic_phase3 || '';
        content = `
            <div class="card-title">
                <span>MQTT Custom Power Meter Bridge</span>
                <button class="delete-btn" onclick="this.closest('.driver-card').remove()">Remove</button>
            </div>
            <div class="form-row">
                <div class="form-group">
                    <label>Meter Name (Identifier)<span class="tooltip-icon" data-tooltip="Unique meter name matched by battery control as grid power source.">?</span></label>
                    <input type="text" class="driver-mqtt-meter-name" value="${escapeHtml(name)}" placeholder="e.g. MainsMeter">
                </div>
                <div class="form-group">
                    <label>Poll Period (s)<span class="tooltip-icon" data-tooltip="Update evaluation frequency interval in seconds.">?</span></label>
                    <input type="number" class="driver-mqtt-meter-poll" value="${escapeHtml(poll)}">
                </div>
                <div class="form-group">
                    <label>Watchdog Timeout (s)<span class="tooltip-icon" data-tooltip="Topic update silence timeout before flagging meter failure.">?</span></label>
                    <input type="number" class="driver-mqtt-meter-watchdog" value="${escapeHtml(data.watchdog_timeout || '')}" placeholder="Default 180">
                </div>
            </div>
            <div class="form-row">
                <div class="form-group">
                    <label>Broker Host / IP<span class="tooltip-icon" data-tooltip="MQTT broker IP address or hostname.">?</span></label>
                    <input type="text" class="driver-mqtt-meter-broker" value="${escapeHtml(broker)}" placeholder="e.g. 192.168.1.5">
                </div>
                <div class="form-group">
                    <label>Broker Port<span class="tooltip-icon" data-tooltip="MQTT broker connection TCP port.">?</span></label>
                    <input type="number" class="driver-mqtt-meter-port" value="${escapeHtml(port)}">
                </div>
                <div class="form-group">
                    <label>Username<span class="tooltip-icon" data-tooltip="Broker authentication username.">?</span></label>
                    <input type="text" class="driver-mqtt-meter-user" value="${escapeHtml(user)}" placeholder="Optional">
                </div>
                <div class="form-group">
                    <label>Password<span class="tooltip-icon" data-tooltip="Broker authentication password.">?</span></label>
                    <input type="password" class="driver-mqtt-meter-pass" value="${escapeHtml(pass)}" placeholder="Optional">
                </div>
            </div>
            <div class="form-row">
                <div class="form-group">
                    <label>MQTT Topic: Total Power (W)</label>
                    <input type="text" class="driver-mqtt-meter-topic-total" value="${escapeHtml(topicTotal)}" placeholder="e.g. sensors/total_power">
                </div>
                <div class="form-group">
                    <label>MQTT Topic: Phase 1 Power (W)</label>
                    <input type="text" class="driver-mqtt-meter-topic-p1" value="${escapeHtml(topicP1)}" placeholder="Optional">
                </div>
                <div class="form-group">
                    <label>MQTT Topic: Phase 2 Power (W)</label>
                    <input type="text" class="driver-mqtt-meter-topic-p2" value="${escapeHtml(topicP2)}" placeholder="Optional">
                </div>
                <div class="form-group">
                    <label>MQTT Topic: Phase 3 Power (W)</label>
                    <input type="text" class="driver-mqtt-meter-topic-p3" value="${escapeHtml(topicP3)}" placeholder="Optional">
                </div>
            </div>
        `;
    } else if (type === 'MQTTInverter') {
        const name = data.inverter_name || 'aurora';
        const broker = data.broker || '';
        const port = data.port !== undefined ? data.port : 1883;
        const user = data.username || '';
        const pass = data.password || '';
        const topicPV1Power = data.topic_pv1_power || '';
        const topicPV2Power = data.topic_pv2_power || '';
        const topicPV1Volt = data.topic_pv1_voltage || '';
        const topicPV2Volt = data.topic_pv2_voltage || '';
        const topicPV1Curr = data.topic_pv1_current || '';
        const topicPV2Curr = data.topic_pv2_current || '';
        const topicGridVolt = data.topic_grid_voltage || '';
        const topicGridCurr = data.topic_grid_current || '';
        const topicGridPow = data.topic_grid_power || '';
        const topicFreq = data.topic_frequency || '';
        const topicTemp = data.topic_temperature || '';
        const topicEnergyToday = data.topic_energy_today || '';
        const topicEnergyTotal = data.topic_energy_total || '';
        const topicBatCap = data.topic_battery_capacity || '';
        const topicBatPow = data.topic_battery_power || '';

        content = `
            <div class="card-title">
                <span>MQTT Custom Inverter Bridge</span>
                <button class="delete-btn" onclick="this.closest('.driver-card').remove()">Remove</button>
            </div>
            <div class="form-row">
                <div class="form-group">
                    <label>Inverter Name (Identifier)<span class="tooltip-icon" data-tooltip="Unique inverter identifier name in system topology.">?</span></label>
                    <input type="text" class="driver-mqtt-inv-name" value="${escapeHtml(name)}" placeholder="e.g. aurora">
                </div>
                <div class="form-group">
                    <label>Broker Host / IP (Optional)<span class="tooltip-icon" data-tooltip="Dedicated MQTT broker IP address if different from main broker.">?</span></label>
                    <input type="text" class="driver-mqtt-inv-broker" value="${escapeHtml(broker)}" placeholder="e.g. 192.168.1.5">
                </div>
                <div class="form-group">
                    <label>Broker Port<span class="tooltip-icon" data-tooltip="MQTT broker TCP port for inverter topic subscription.">?</span></label>
                    <input type="number" class="driver-mqtt-inv-port" value="${escapeHtml(port)}">
                </div>
            </div>
            <div class="form-row">
                <div class="form-group">
                    <label>Username<span class="tooltip-icon" data-tooltip="Broker basic auth username.">?</span></label>
                    <input type="text" class="driver-mqtt-inv-user" value="${escapeHtml(user)}" placeholder="Optional">
                </div>
                <div class="form-group">
                    <label>Password<span class="tooltip-icon" data-tooltip="Broker basic auth password.">?</span></label>
                    <input type="password" class="driver-mqtt-inv-pass" value="${escapeHtml(pass)}" placeholder="Optional">
                </div>
            </div>
            <h4 style="margin-top: 15px; margin-bottom: 5px; color: var(--primary);">Configurable MQTT Topics (Inputs)</h4>
            <div class="form-row" style="display: grid; grid-template-columns: 1fr 1fr; gap: 10px;">
                <div class="form-group">
                    <label>PV1 Power Topic</label>
                    <input type="text" class="driver-mqtt-inv-topic-pv1-power" value="${escapeHtml(topicPV1Power)}" placeholder="e.g. emon/aurora/power_in_1">
                </div>
                <div class="form-group">
                    <label>PV2 Power Topic</label>
                    <input type="text" class="driver-mqtt-inv-topic-pv2-power" value="${escapeHtml(topicPV2Power)}" placeholder="e.g. emon/aurora/power_in_2">
                </div>
                <div class="form-group">
                    <label>PV1 Voltage Topic</label>
                    <input type="text" class="driver-mqtt-inv-topic-pv1-voltage" value="${escapeHtml(topicPV1Volt)}">
                </div>
                <div class="form-group">
                    <label>PV2 Voltage Topic</label>
                    <input type="text" class="driver-mqtt-inv-topic-pv2-voltage" value="${escapeHtml(topicPV2Volt)}">
                </div>
                <div class="form-group">
                    <label>PV1 Current Topic</label>
                    <input type="text" class="driver-mqtt-inv-topic-pv1-current" value="${escapeHtml(topicPV1Curr)}">
                </div>
                <div class="form-group">
                    <label>PV2 Current Topic</label>
                    <input type="text" class="driver-mqtt-inv-topic-pv2-current" value="${escapeHtml(topicPV2Curr)}">
                </div>
                <div class="form-group">
                    <label>Grid Voltage Topic</label>
                    <input type="text" class="driver-mqtt-inv-topic-grid-voltage" value="${escapeHtml(topicGridVolt)}">
                </div>
                <div class="form-group">
                    <label>Grid Current Topic</label>
                    <input type="text" class="driver-mqtt-inv-topic-grid-current" value="${escapeHtml(topicGridCurr)}">
                </div>
                <div class="form-group">
                    <label>Grid Power Topic</label>
                    <input type="text" class="driver-mqtt-inv-topic-grid-power" value="${escapeHtml(topicGridPow)}">
                </div>
                <div class="form-group">
                    <label>Frequency Topic</label>
                    <input type="text" class="driver-mqtt-inv-topic-frequency" value="${escapeHtml(topicFreq)}">
                </div>
                <div class="form-group">
                    <label>Temperature Topic</label>
                    <input type="text" class="driver-mqtt-inv-topic-temperature" value="${escapeHtml(topicTemp)}">
                </div>
                <div class="form-group">
                    <label>Energy Today Topic</label>
                    <input type="text" class="driver-mqtt-inv-topic-energy-today" value="${escapeHtml(topicEnergyToday)}">
                </div>
                <div class="form-group">
                    <label>Energy Total Topic</label>
                    <input type="text" class="driver-mqtt-inv-topic-energy-total" value="${escapeHtml(topicEnergyTotal)}">
                </div>
                <div class="form-group" style="grid-column: span 2; display: grid; grid-template-columns: 1fr 1fr; gap: 10px;">
                    <div>
                        <label>Battery Capacity Topic</label>
                        <input type="text" class="driver-mqtt-inv-topic-battery-capacity" value="${escapeHtml(topicBatCap)}">
                    </div>
                    <div>
                        <label>Battery Power Topic</label>
                        <input type="text" class="driver-mqtt-inv-topic-battery-power" value="${escapeHtml(topicBatPow)}">
                    </div>
                </div>
            </div>
        `;
    }

    card.innerHTML = content;
    container.appendChild(card);
}

// Loading configuration to Forms
async function loadConfig(configData = null) {
    try {
        let config = configData;
        if (!config) {
            const r = await fetch('/api/config');
            if (!r.ok) return;
            config = await r.json();
        }
        currentConfig = config;

        // Load MQTT
        const mqtt = config.MQTT || {};
        const mqttEnabled = mqtt.enabled !== false;
        document.getElementById('mqtt-enable').checked = mqttEnabled;
        document.getElementById('mqtt-broker').value = mqtt.broker || '';
        document.getElementById('mqtt-port').value = mqtt.port || '';
        document.getElementById('mqtt-username').value = mqtt.username || '';
        document.getElementById('mqtt-password').value = mqtt.password || '';
        document.getElementById('mqtt-base').value = mqtt["base-topic"] || '';
        document.getElementById('mqtt-ha-discovery').checked = mqtt["home-assistant-discovery"] !== false;
        document.getElementById('mqtt-ha-prefix').value = mqtt["home-assistant-prefix"] || '';
        toggleFormSection('mqtt-section', mqttEnabled);

        // Load History
        const history = config.History || {};
        const historyEnabled = history.enabled !== false;
        document.getElementById('history-enabled').checked = historyEnabled;
        document.getElementById('history-flush-interval').value = history["flush-interval-mins"] || history.flush_interval_mins || 30;
        document.getElementById('history-retention-days').value = history["retention-days"] || history.retention_days || 365;
        toggleFormSection('history-section', historyEnabled);

        // Clear dynamic drivers container
        const driversContainer = document.getElementById('drivers-list-container');
        driversContainer.innerHTML = '';

        // 1. Load Solax Wifi
        const wifi = config["Solax-Wifi"];
        if (wifi && wifi.inverters) {
            const sortedWifi = [...wifi.inverters].sort();
            sortedWifi.forEach(ip => {
                renderDriverCard('Solax-Wifi', {
                    inverter: ip,
                    poll_period: wifi["poll-period"] || wifi.poll_period || 10,
                    timeout: wifi.timeout || 5
                });
            });
        }

        // 2. Load Solax Modbus Standard
        const modbus = config["Solax-Modbus"];
        if (modbus && modbus.inverters) {
            const sortedModbus = modbus.inverters.map((name, idx) => {
                return {
                    name: name,
                    host: (modbus.hostnames && modbus.hostnames[idx]) ? modbus.hostnames[idx] : ''
                };
            });
            sortedModbus.sort((a, b) => a.name.localeCompare(b.name));
            sortedModbus.forEach(item => {
                renderDriverCard('Solax-Modbus', {
                    inverter: item.name,
                    hostname: item.host,
                    poll_period: modbus["poll-period"] || modbus.poll_period || 10,
                    timeout: modbus.timeout || 5,
                    password: modbus["installer-password"] || modbus.installer_password || '',
                    power_budget_avg_samples: modbus["power-budget-avg-samples"] || modbus.power_budget_avg_samples || 30
                });
            });
        }

        // 3. Load Solax G3 & G4 Modbus
        const loadModbusDriverGroup = (type, key) => {
            const drv = config[key];
            if (drv && drv.inverters) {
                const sorted = drv.inverters.map((name, idx) => ({
                    name: name,
                    host: (drv.hostnames && drv.hostnames[idx]) ? drv.hostnames[idx] : ''
                }));
                sorted.sort((a, b) => a.name.localeCompare(b.name));
                sorted.forEach(item => {
                    renderDriverCard(type, {
                        inverter: item.name,
                        hostname: item.host,
                        poll_period: drv["poll-period"] || drv.poll_period || 1,
                        timeout: drv.timeout || 5,
                        password: drv["installer-password"] || drv.installer_password || '',
                        power_budget_avg_samples: drv["power-budget-avg-samples"] || drv.power_budget_avg_samples || 30
                    });
                });
            }
        };

        loadModbusDriverGroup('Solax-G3-Modbus', 'Solax-G3-Modbus');
        loadModbusDriverGroup('Solax-G4-Modbus', 'Solax-G4-Modbus');

        // 4. Load SDM630
        const sdm = config.SDM630Modbusv2;
        if (sdm && sdm.ports) {
            const sortedSdm = [...sdm.ports].sort();
            sortedSdm.forEach(port => {
                renderDriverCard('SDM630Modbusv2', {
                    port: port,
                    poll_period: sdm["poll-period"] || sdm.poll_period || 1,
                    extended_poll_period: sdm["extended-poll-period"] || sdm.extended_poll_period || 60,
                    timeout: sdm.timeout || 1,
                    baud: sdm.baud || 38400,
                    parity: sdm.parity || 'E',
                    stopbits: sdm.stopbits || 1,
                    watchdog_timeout: sdm["watchdog-timeout"] || sdm.watchdog_timeout || null
                });
            });
        }

        // 5. Load DTSU666
        const dtsu = config.DTSU666;
        if (dtsu && dtsu.ports) {
            const sortedDtsu = [...dtsu.ports].sort();
            sortedDtsu.forEach(port => {
                renderDriverCard('DTSU666', {
                    port: port,
                    poll_period: dtsu["poll-period"] || dtsu.poll_period || 1,
                    timeout: dtsu.timeout || 1,
                    baud: dtsu.baud || 9600,
                    parity: dtsu.parity || 'N',
                    stopbits: dtsu.stopbits || 1,
                    watchdog_timeout: dtsu["watchdog-timeout"] || dtsu.watchdog_timeout || null
                });
            });
        }

        // 6. Load MQTT Custom Power Meter
        const mqMeter = config.MQTTPowerMeter;
        if (mqMeter && mqMeter.meters) {
            const sortedMeters = [...mqMeter.meters].sort();
            sortedMeters.forEach(meterName => {
                const mDev = mqMeter[meterName] || mqMeter.meter_devices?.[meterName] || {};
                renderDriverCard('MQTTPowerMeter', {
                    meter_name: meterName,
                    poll_period: mqMeter["poll-period"] || mqMeter.poll_period || 10,
                    broker: mDev.broker || '',
                    port: mDev.port || 1883,
                    username: mDev.username || '',
                    password: mDev.password || '',
                    topic_total: mDev.topic_total || mDev["topic-total"] || '',
                    topic_phase1: mDev.topic_phase1 || mDev["topic-phase1"] || '',
                    topic_phase2: mDev.topic_phase2 || mDev["topic-phase2"] || '',
                    topic_phase3: mDev.topic_phase3 || mDev["topic-phase3"] || '',
                    watchdog_timeout: mDev["watchdog-timeout"] || mDev.watchdog_timeout || null
                });
            });
        }

        // 7. Load MQTT Custom Inverters
        const mqInverters = config.MQTTInverter;
        if (mqInverters && mqInverters.inverters) {
            const sortedMqInverters = [...mqInverters.inverters].sort();
            sortedMqInverters.forEach(invName => {
                const iDev = mqInverters[invName] || mqInverters.inverter_devices?.[invName] || {};
                renderDriverCard('MQTTInverter', {
                    inverter_name: invName,
                    broker: iDev.broker || '',
                    port: iDev.port || 1883,
                    username: iDev.username || '',
                    password: iDev.password || '',
                    topic_pv1_power: iDev.topic_pv1_power || iDev["topic-pv1-power"] || '',
                    topic_pv2_power: iDev.topic_pv2_power || iDev["topic-pv2-power"] || '',
                    topic_pv1_voltage: iDev.topic_pv1_voltage || iDev["topic-pv1-voltage"] || '',
                    topic_pv2_voltage: iDev.topic_pv2_voltage || iDev["topic-pv2-voltage"] || '',
                    topic_pv1_current: iDev.topic_pv1_current || iDev["topic-pv1-current"] || '',
                    topic_pv2_current: iDev.topic_pv2_current || iDev["topic-pv2-current"] || '',
                    topic_grid_voltage: iDev.topic_grid_voltage || iDev["topic-grid-voltage"] || '',
                    topic_grid_current: iDev.topic_grid_current || iDev["topic-grid-current"] || '',
                    topic_grid_power: iDev.topic_grid_power || iDev["topic-grid-power"] || '',
                    topic_frequency: iDev.topic_frequency || iDev["topic-frequency"] || '',
                    topic_temperature: iDev.topic_temperature || iDev["topic-temperature"] || '',
                    topic_energy_today: iDev.topic_energy_today || iDev["topic-energy-today"] || '',
                    topic_energy_total: iDev.topic_energy_total || iDev["topic-energy-total"] || '',
                    topic_battery_capacity: iDev.topic_battery_capacity || iDev["topic-battery-capacity"] || '',
                    topic_battery_power: iDev.topic_battery_power || iDev["topic-battery-power"] || ''
                });
            });
        }

        // Load Battery Control Config
        const bat = config["Solax-BatteryControl"];
        document.getElementById('battery-enable').checked = !!bat;
        toggleFormSection('battery-section', !!bat);
        if (bat) {
            document.getElementById('battery-source').value = bat.source || '';
            document.getElementById('battery-tz').value = bat.timezone || 'UTC';
            document.getElementById('battery-grid-target').value = bat["grid-target"] || 0.0;
            document.getElementById('battery-init-mode').value = bat["initial-mode"] || 'Auto';
            document.getElementById('battery-linked').checked = bat["linked-batteries"] === true;
            document.getElementById('battery-hysteresis').value = bat["min-charge-hysteresis"] !== undefined ? bat["min-charge-hysteresis"] : '';
            const marginVal = bat["auto-cost-margin"] !== undefined ? bat["auto-cost-margin"] : (bat["auto_cost_margin"] !== undefined ? bat["auto_cost_margin"] : '');
            document.getElementById('battery-auto-margin').value = (marginVal !== null && marginVal !== undefined) ? marginVal : '';
            document.getElementById('battery-cycle-cost').value = bat["cycle-cost-cents"] ?? bat["cycle_cost_cents"] ?? '';
            document.getElementById('battery-forecast-soc').checked = bat["forecast-soc-enabled"] === true || bat["forecast_soc_enabled"] === true;
            document.getElementById('battery-forecast-safety').value = bat["forecast-solar-safety-factor"] ?? bat["forecast_solar_safety_factor"] ?? '';

            // Load Instant controls defaults
            const gridTarget = bat["grid-target"] || 0.0;
            document.getElementById('instant-target-val').value = gridTarget;
            document.getElementById('instant-target-slider').value = gridTarget;
            colorScrollbox(gridTarget);

            // Render inverter constraints list
            const listDiv = document.getElementById('inverters-constraints-list');
            if (listDiv) {
                listDiv.innerHTML = '';
                const definedInverters = getDefinedInverters(config);
                definedInverters.sort(); // Sort alphabetically by inverter name
                
                const existingConstraints = bat.inverter || {};
                definedInverters.forEach(name => {
                    const inv = existingConstraints[name] || {
                        phase: 1,
                        "max-charge": 2000.0,
                        "max-discharge": 2000.0,
                        "battery-capacity": 0.0,
                        "max-charge-pct": 100,
                        "min-charge-pct": 10,
                        "use-total-power": false,
                        "control-grid-power": false,
                        "no-pv": false
                    };
                    renderInverterConstraintCard(name, inv);
                });
            }
        }

        // Load TOU Periods
        const periodsContainer = document.getElementById('periods-list-container');
        periodsContainer.innerHTML = '';
        if (bat && bat.period) {
            const sortedPeriods = Object.keys(bat.period).sort();
            sortedPeriods.forEach(pName => {
                const per = bat.period[pName];
                renderPeriodCard(pName, per);
            });
        }

        // Load Tariff Settings
        const tariff = (bat && bat.tariff) ? bat.tariff : null;
        if (tariff) {
            const tType = tariff.type;
            document.getElementById('tariff-type').value = tType;
            toggleTariffType(tType);

            if (tType === 'flat') {
                document.getElementById('flat-import-rate').value = tariff["import-rate"] || '';
                document.getElementById('flat-export-rate').value = tariff["export-rate"] || '';
            } else if (tType === 'tou') {
                const tariffList = document.getElementById('tariff-tou-periods-list');
                tariffList.innerHTML = '';
                if (tariff.periods) {
                    const sortedTariffPeriods = [...tariff.periods];
                    sortedTariffPeriods.sort((a, b) => a.name.localeCompare(b.name));
                    sortedTariffPeriods.forEach(p => {
                        renderTariffTOUPeriodCard(p.name, {
                            start: p.start,
                            end: p.end,
                            import_rate: p["import-rate"],
                            export_rate: p["export-rate"]
                        });
                    });
                }
            } else if (tType === 'amber') {
                document.getElementById('amber-api-key').value = tariff["api-key"] || '';
                document.getElementById('amber-api-url').value = tariff["api-url"] || '';
                document.getElementById('amber-neg-export-prevent').checked = tariff["negative-export-prevent"] === true;
                
                const lpc = tariff["low-price-charge"] === true;
                document.getElementById('amber-low-price-charge').checked = lpc;
                toggleFormSection('amber-low-price-group', lpc);
                document.getElementById('amber-low-price-threshold').value = tariff["low-price-threshold"] || '';

                const hpd = tariff["high-price-discharge"] === true;
                document.getElementById('amber-high-price-discharge').checked = hpd;
                toggleFormSection('amber-high-price-group', hpd);
                document.getElementById('amber-high-price-threshold').value = tariff["high-price-threshold"] || '';

                const hpDyn = tariff["high-price-dynamic"] === true;
                document.getElementById('amber-high-price-dynamic').checked = hpDyn;
                toggleFormSection('amber-dynamic-group', hpDyn);
                document.getElementById('amber-high-price-reserve-soc').value = tariff["high-price-reserve-soc"] ?? '';
                document.getElementById('amber-high-price-floor').value = tariff["high-price-floor"] ?? '';
                document.getElementById('amber-solar-generation-start').value = tariff["solar-generation-start"] || '';
            }
        } else {
            document.getElementById('tariff-type').value = 'none';
            toggleTariffType('none');
        }

        // Load Demand settings
        const demand = (bat && bat.demand) ? bat.demand : null;
        if (demand) {
            document.getElementById('demand-start').value = demand.start || '';
            document.getElementById('demand-end').value = demand.end || '';
            document.getElementById('demand-rate').value = demand.rate || '';
        } else {
            document.getElementById('demand-start').value = '';
            document.getElementById('demand-end').value = '';
            document.getElementById('demand-rate').value = '';
        }

        // Load EmonCMS
        const emon = config.emoncms;
        document.getElementById('emon-enable').checked = !!emon;
        toggleFormSection('emon-section', !!emon);
        if (emon) {
            document.getElementById('emon-server').value = emon.server || '';
            document.getElementById('emon-timeout').value = emon.timeout || 5;
            document.getElementById('emon-api').value = emon.api_key || '';
        }

        // Load InfluxDB
        const influx = config.influx;
        document.getElementById('influx-enable').checked = !!influx;
        toggleFormSection('influx-section', !!influx);
        if (influx) {
            document.getElementById('influx-url').value = influx.influx_url || '';
            document.getElementById('influx-db').value = influx.influx_database || '';
            document.getElementById('influx-measurement').value = influx.influx_measurement || '';
            document.getElementById('influx-rp').value = influx.influx_retention_policy || 'autogen';
            document.getElementById('influx-user').value = influx.influx_user || '';
            document.getElementById('influx-pass').value = influx.influx_pass || '';
        }

        // Load Location Settings
        const loc = config.Location;
        if (loc) {
            document.getElementById('location-lat').value = loc.latitude !== undefined && loc.latitude !== null ? loc.latitude : '';
            document.getElementById('location-lon').value = loc.longitude !== undefined && loc.longitude !== null ? loc.longitude : '';
        } else {
            document.getElementById('location-lat').value = '';
            document.getElementById('location-lon').value = '';
        }
        
        const arraysContainer = document.getElementById('location-arrays-list');
        if (arraysContainer) {
            arraysContainer.innerHTML = '';
            const definedInverters = getDefinedInverters(config);
            definedInverters.sort((a, b) => a.localeCompare(b, undefined, {numeric: true, sensitivity: 'base'}));
            const renderedArrayNames = new Set();
            const existingArrays = {};
            if (loc && loc.arrays) {
                loc.arrays.forEach(arr => {
                    if (arr && arr.name) existingArrays[arr.name] = arr;
                });
            }
            
            definedInverters.forEach(inv => {
                const pv1Name = `${inv} PV1`;
                const pv2Name = `${inv} PV2`;
                
                if (shouldShowPvArray(config, inv, 'PV1')) {
                    const pv1Data = existingArrays[pv1Name] || { name: pv1Name, "capacity-w": 3000.0, tilt: 20.0, azimuth: 0.0 };
                    renderPvArrayCard(pv1Data);
                    renderedArrayNames.add(pv1Name);
                }
                if (shouldShowPvArray(config, inv, 'PV2')) {
                    const pv2Data = existingArrays[pv2Name] || { name: pv2Name, "capacity-w": 3000.0, tilt: 20.0, azimuth: 0.0 };
                    renderPvArrayCard(pv2Data);
                    renderedArrayNames.add(pv2Name);
                }
            });

            // Also render any custom or pre-existing arrays from loc.arrays that were not matched
            if (loc && loc.arrays) {
                loc.arrays.forEach(arr => {
                    if (arr && arr.name && !renderedArrayNames.has(arr.name)) {
                        const invName = getInverterFromTopicOrName(arr.name, config);
                        if (invName && isNoPvInverter(invName, config)) {
                            return;
                        }
                        renderPvArrayCard(arr);
                        renderedArrayNames.add(arr.name);
                    }
                });
            }

            if (renderedArrayNames.size === 0) {
                arraysContainer.innerHTML = '<div class="text-muted" style="padding: 20px; text-align: center;">No PV arrays configured or all inverters configured with "Battery only (No PV)".</div>';
            }
        }

        updateHeaderButtons();
    } catch (e) {
        console.error("Failed to load config backend", e);
    }
}

function isConfigPopulated(config) {
    if (!config) return false;

    // Check if any hardware driver has configured items
    if (config["Solax-Wifi"] && config["Solax-Wifi"].inverters && config["Solax-Wifi"].inverters.length > 0) return true;
    if (config["Solax-Modbus"] && config["Solax-Modbus"].inverters && config["Solax-Modbus"].inverters.length > 0) return true;
    if (config["Solax-G3-Modbus"] && config["Solax-G3-Modbus"].inverters && config["Solax-G3-Modbus"].inverters.length > 0) return true;
    if (config["Solax-G4-Modbus"] && config["Solax-G4-Modbus"].inverters && config["Solax-G4-Modbus"].inverters.length > 0) return true;
    if (config.SDM630Modbusv2 && config.SDM630Modbusv2.ports && config.SDM630Modbusv2.ports.length > 0) return true;
    if (config.DTSU666 && config.DTSU666.ports && config.DTSU666.ports.length > 0) return true;
    if (config.MQTTPowerMeter && config.MQTTPowerMeter.meters && config.MQTTPowerMeter.meters.length > 0) return true;
    if (config.MQTTInverter && config.MQTTInverter.inverters && config.MQTTInverter.inverters.length > 0) return true;

    // Check if emoncms is configured
    if (config.emoncms && (config.emoncms.server || config.emoncms.api_key)) return true;

    // Check if InfluxDB is configured
    if (config.influx && (config.influx.influx_url || config.influx.influx_database)) return true;

    // Check if Battery Control / periods / tariff are configured
    const bat = config["Solax-BatteryControl"];
    if (bat) {
        if (bat.inverter && Object.keys(bat.inverter).length > 0) return true;
        if (bat.period && Object.keys(bat.period).length > 0) return true;
        if (bat.tariff && bat.tariff.type && bat.tariff.type !== 'none') return true;
        if (bat.demand && bat.demand.start && bat.demand.end) return true;
    }

    // Check if MQTT is customized from default empty values
    const mqtt = config.MQTT;
    if (mqtt) {
        if (mqtt.broker && mqtt.broker !== "127.0.0.1") return true;
        if (mqtt.port && mqtt.port !== 1883) return true;
        if (mqtt.username || mqtt.password) return true;
        if (mqtt["base-topic"] && mqtt["base-topic"] !== "sensors") return true;
    }

    // Check if Location is configured
    if (config.Location && (config.Location.latitude || config.Location.longitude)) return true;

    return false;
}

function updateHeaderButtons() {
    const importBtn = document.querySelector('.btn-import');
    if (importBtn) {
        if (isConfigPopulated(currentConfig)) {
            importBtn.style.display = 'none';
        } else {
            importBtn.style.display = 'inline-block';
        }
    }
}

// Dynamic Card Rendering helpers
function renderInverterConstraintCard(name, inv) {
    const listDiv = document.getElementById('inverters-constraints-list');
    const card = document.createElement('div');
    card.className = 'list-item-card inverter-constraint-card';
    card.style.display = 'flex';
    card.style.flexDirection = 'column';
    card.style.gap = '15px';
    card.style.marginBottom = '20px';
    
    let calcCapText = "N/A";
    if (typeof lastStatusData !== 'undefined' && lastStatusData && lastStatusData.inverters && lastStatusData.inverters[name]) {
        const invStatus = lastStatusData.inverters[name];
        if (invStatus.calculated_battery_capacity !== undefined && invStatus.calculated_battery_capacity !== null) {
            calcCapText = `${invStatus.calculated_battery_capacity.toFixed(2)} kWh`;
        }
    }

    card.innerHTML = `
        <div style="display: flex; justify-content: space-between; align-items: center; border-bottom: 1px solid rgba(255,255,255,0.1); padding-bottom: 10px;">
            <span class="card-subtitle" style="font-weight: bold; font-size: 1.1em; color: var(--accent);">Inverter: ${escapeHtml(name)}</span>
            <input type="hidden" class="inv-name" value="${escapeHtml(name)}">
        </div>
        <div style="flex: 1; display: flex; flex-direction: column; gap: 10px;">
            <div class="form-row">
                <div class="form-group">
                    <label>Wiring Phase<span class="tooltip-icon" data-tooltip="AC phase connection (1 for Single-phase or Phase A, 2 for Phase B, 3 for Phase C).">?</span></label>
                    <input type="number" class="inv-phase" value="${inv.phase || 1}">
                </div>
                <div class="form-group">
                    <label>Max Charge Rate (W)<span class="tooltip-icon" data-tooltip="Maximum continuous battery charging power limit in Watts for this inverter.">?</span></label>
                    <input type="number" class="inv-max-charge" value="${inv["max-charge"] || 2000}">
                </div>
                <div class="form-group">
                    <label>Max Discharge Rate (W)<span class="tooltip-icon" data-tooltip="Maximum continuous battery discharge power limit in Watts for this inverter.">?</span></label>
                    <input type="number" class="inv-max-discharge" value="${inv["max-discharge"] || 2000}">
                </div>
            </div>
            <div class="form-row">
                <div class="form-group">
                    <label>Battery Capacity (kWh)<span class="tooltip-icon" data-tooltip="Total nominal battery capacity attached to this inverter in kWh.">?</span></label>
                    <input type="number" step="0.1" class="inv-battery-capacity" value="${inv["battery-capacity"] || inv.battery_capacity || 0.0}">
                </div>
                <div class="form-group">
                    <label>Calculated Battery Capacity<span class="tooltip-icon" data-tooltip="Capacity estimated automatically from telemetry SOC state transitions over time.">?</span></label>
                    <input type="text" class="inv-calc-capacity" value="${calcCapText}" readonly style="background: rgba(255,255,255,0.05); color: #ccc;">
                </div>
                <div class="form-group">
                    <label>Max Charge (%)<span class="tooltip-icon" data-tooltip="Maximum allowed battery State of Charge percentage cutoff limit.">?</span></label>
                    <input type="number" min="0" max="100" class="inv-max-charge-pct" value="${inv["max-charge-pct"] || inv.max_charge_pct || 100}">
                </div>
                <div class="form-group">
                    <label>Min Charge (%)<span class="tooltip-icon" data-tooltip="Minimum allowed battery State of Charge percentage cutoff limit.">?</span></label>
                    <input type="number" min="0" max="100" class="inv-min-charge-pct" value="${inv["min-charge-pct"] || inv.min_charge_pct || 10}">
                </div>
            </div>
            <div class="form-row">
                <div class="checkbox-group">
                    <input type="checkbox" class="inv-use-total" ${inv["use-total-power"] ? 'checked' : ''}>
                    <label>Regulate Total Grid Power<span class="tooltip-icon" data-tooltip="When checked, regulates three-phase total grid power instead of single phase.">?</span></label>
                </div>
                <div class="checkbox-group">
                    <input type="checkbox" class="inv-grid-control" ${inv["control-grid-power"] ? 'checked' : ''}>
                    <label>Grid Power Control mode<span class="tooltip-icon" data-tooltip="Enables active power command regulation for this inverter.">?</span></label>
                </div>
                <div class="checkbox-group">
                    <input type="checkbox" class="inv-no-pv" ${inv["no-pv"] || inv.no_pv ? 'checked' : ''}>
                    <label>Battery only (No PV)<span class="tooltip-icon" data-tooltip="Check if this inverter has no solar panels attached and operates purely as battery storage.">?</span></label>
                </div>
            </div>
        </div>
    `;
    listDiv.appendChild(card);
}

function renderPeriodCard(pName, per) {
    const container = document.getElementById('periods-list-container');
    const card = document.createElement('div');
    card.className = 'list-item-card period-card';
    card.innerHTML = `
        <div style="flex: 1; display: flex; flex-direction: column; gap: 10px;">
            <div class="form-row">
                <div class="form-group">
                    <label>Period Identifier<span class="tooltip-icon" data-tooltip="Custom label for this control period window (e.g. Peak, Demand, Off-Peak).">?</span></label>
                    <input type="text" class="period-name" value="${escapeHtml(pName)}">
                </div>
                <div class="form-group">
                    <label>Start Time<span class="tooltip-icon" data-tooltip="Start time of the period in HH:MM:SS 24-hour format.">?</span></label>
                    <input type="text" class="period-start" value="${escapeHtml(per.start || '00:00:00')}">
                </div>
                <div class="form-group">
                    <label>End Time<span class="tooltip-icon" data-tooltip="End time of the period in HH:MM:SS 24-hour format.">?</span></label>
                    <input type="text" class="period-end" value="${escapeHtml(per.end || '23:59:59')}">
                </div>
                <div class="form-group">
                    <label>Min SOC (%)<span class="tooltip-icon" data-tooltip="Target minimum battery State of Charge percentage during this period.">?</span></label>
                    <input type="number" class="period-min-charge" value="${per["min-charge"] || 20}">
                </div>
            </div>
            <div class="form-row">
                <div class="form-group">
                    <label>Force Discharge Rate (W)<span class="tooltip-icon" data-tooltip="Optional fixed discharge power override in Watts for this period. Leave blank for auto regulation.">?</span></label>
                    <input type="number" class="period-force-discharge" value="${per["force-discharge"] || ''}" placeholder="None">
                </div>
                <div class="form-group">
                    <label>Hysteresis (%)<span class="tooltip-icon" data-tooltip="Period-specific min charge deadband percentage. Leave blank to use global setting.">?</span></label>
                    <input type="number" class="period-min-charge-hysteresis" value="${per["min-charge-hysteresis"] !== undefined ? per["min-charge-hysteresis"] : ''}" placeholder="e.g. 3">
                </div>
                <div class="checkbox-group">
                    <input type="checkbox" class="period-grid-charge" ${per["grid-charge"] ? 'checked' : ''}>
                    <label>Allow Charging from Grid<span class="tooltip-icon" data-tooltip="Allows batteries to charge from grid if SOC falls below minimum during this period.">?</span></label>
                </div>
                <div class="checkbox-group">
                    <input type="checkbox" class="period-grace" ${per.grace ? 'checked' : ''}>
                    <label>Enable Grace Capacity early stops<span class="tooltip-icon" data-tooltip="Provides temporary battery discharge grace buffer when exiting charge period.">?</span></label>
                </div>
                <div class="checkbox-group">
                    <input type="checkbox" class="period-prefer-battery" ${per["prefer-battery"] ? 'checked' : ''}>
                    <label>Prioritize Battery Charge<span class="tooltip-icon" data-tooltip="Prioritizes charging battery from solar PV before supplying home load.">?</span></label>
                </div>
                <div class="checkbox-group">
                    <input type="checkbox" class="period-ignore-cost-margin" ${per["ignore-cost-margin"] ? 'checked' : ''}>
                    <label>Ignore Cost Margin (Discharge regardless of price)<span class="tooltip-icon" data-tooltip="Permits battery discharging to meet load/feed-in targets regardless of electricity spot price vs unit cost.">?</span></label>
                </div>
            </div>
        </div>
        <button class="sub-btn danger" style="margin-left: 20px;" onclick="this.parentElement.remove()">Remove</button>
    `;
    container.appendChild(card);
}

function addTOUPeriod() {
    renderPeriodCard('NewPeriod', {
        start: '00:00:00',
        end: '23:59:59',
        "min-charge": 20,
        "grid-charge": false,
        grace: false,
        "prefer-battery": false,
        "ignore-cost-margin": false
    });
}

function toggleTariffType(type) {
    document.querySelectorAll('.tariff-section').forEach(s => s.style.display = 'none');
    if (type === 'flat') {
        document.getElementById('tariff-section-flat').style.display = 'block';
    } else if (type === 'tou') {
        document.getElementById('tariff-section-tou').style.display = 'block';
    } else if (type === 'amber') {
        document.getElementById('tariff-section-amber').style.display = 'block';
    }
}

function renderTariffTOUPeriodCard(pName, per) {
    const container = document.getElementById('tariff-tou-periods-list');
    const card = document.createElement('div');
    card.className = 'list-item-card tariff-tou-period-card';
    card.innerHTML = `
        <div style="flex: 1; display: flex; flex-direction: column; gap: 10px;">
            <div class="form-row">
                <div class="form-group">
                    <label>Period Name<span class="tooltip-icon" data-tooltip="Label for this tariff pricing window (e.g. Peak, Shoulder, Off-Peak).">?</span></label>
                    <input type="text" class="tariff-period-name" value="${escapeHtml(pName)}">
                </div>
                <div class="form-group">
                    <label>Start Time<span class="tooltip-icon" data-tooltip="Start time of tariff rate in HH:MM:SS 24-hour format.">?</span></label>
                    <input type="text" class="tariff-period-start" value="${escapeHtml(per.start || '00:00:00')}">
                </div>
                <div class="form-group">
                    <label>End Time<span class="tooltip-icon" data-tooltip="End time of tariff rate in HH:MM:SS 24-hour format.">?</span></label>
                    <input type="text" class="tariff-period-end" value="${escapeHtml(per.end || '23:59:59')}">
                </div>
                <div class="form-group">
                    <label>Import Rate (c/kWh)<span class="tooltip-icon" data-tooltip="Grid import purchase cost rate in cents per kWh during this period.">?</span></label>
                    <input type="number" step="0.01" class="tariff-period-import" value="${per.import_rate || 0.0}">
                </div>
                <div class="form-group">
                    <label>Export Rate (c/kWh)<span class="tooltip-icon" data-tooltip="Feed-in export sell rate in cents per kWh during this period.">?</span></label>
                    <input type="number" step="0.01" class="tariff-period-export" value="${per.export_rate || 0.0}">
                </div>
            </div>
        </div>
        <button class="sub-btn danger" style="margin-left: 20px;" onclick="this.parentElement.remove()">Remove</button>
    `;
    container.appendChild(card);
}

function addTariffTOUPeriod() {
    renderTariffTOUPeriodCard('Peak', {
        start: '00:00:00',
        end: '23:59:59',
        import_rate: 30.0,
        export_rate: 10.0
    });
}

function renderPvArrayCard(array) {
    const container = document.getElementById('location-arrays-list');
    if (!container) return;
    
    const series = parseInt(array["series-modules"] || array.series_modules || 0);
    const parallel = parseInt(array["parallel-strings"] || array.parallel_strings || 0);
    const qty = series * parallel;
    const vmp = parseFloat(array.vmp || 0.0);
    const imp = parseFloat(array.imp || 0.0);
    
    const computedCapacity = qty * vmp * imp;
    const initialCapacity = computedCapacity > 0 ? Math.round(computedCapacity) : (array["capacity-w"] !== undefined ? array["capacity-w"] : (array.capacity_w !== undefined ? array.capacity_w : 3000.0));
    const initialQuantity = qty > 0 ? qty : (array.quantity || '');

    const parts = array.name.split(' ');
    let copyButtonHtml = '';
    if (parts.length >= 2 && (parts[1] === 'PV1' || parts[1] === 'PV2')) {
        const otherStr = parts[1] === 'PV1' ? 'PV2' : 'PV1';
        const hasOther = typeof currentConfig !== 'undefined' && currentConfig && shouldShowPvArray(currentConfig, parts[0], otherStr);
        if (hasOther) {
            copyButtonHtml = `<button class="sub-btn" onclick="copyPvArraySpecs(this)">Copy from ${otherStr}</button>`;
        }
    }

    const card = document.createElement('div');
    card.className = 'list-item-card pv-array-card';
    card.style.display = 'flex';
    card.style.flexDirection = 'column';
    card.style.gap = '15px';
    card.style.marginBottom = '20px';

    card.innerHTML = `
        <div style="display: flex; justify-content: space-between; align-items: center; border-bottom: 1px solid rgba(255,255,255,0.1); padding-bottom: 10px; margin-bottom: 10px;">
            <span class="card-subtitle" style="font-weight: bold; font-size: 1.1em; color: var(--accent);">${escapeHtml(array.name)}</span>
            <div style="display: flex; gap: 10px;">
                <button class="sub-btn" data-array-name="${escapeHtml(array.name)}" onclick="inferOrientation(this.dataset.arrayName, this)">Infer Tilt & Azimuth</button>
                ${copyButtonHtml}
                <button class="sub-btn danger" onclick="clearPvArraySpecs(this)">Clear Specs</button>
            </div>
        </div>
        
        <!-- SUB-PANEL 1: Geometry & Output -->
        <div class="pv-sub-panel" style="background: rgba(255, 255, 255, 0.015); border: 1px solid rgba(255, 255, 255, 0.03); border-radius: 8px; padding: 15px; margin-bottom: 5px;">
            <div style="font-weight: 600; font-size: 0.95em; color: var(--accent); margin-bottom: 12px; border-bottom: 1px solid rgba(255,255,255,0.05); padding-bottom: 6px;">1. Array Geometry & Output</div>
            <div style="display: grid; grid-template-columns: 1fr 1fr; gap: 15px;">
                <div class="form-group">
                    <label>Array Name</label>
                    <input type="text" class="array-name" value="${escapeHtml(array.name)}" readonly style="background: rgba(255,255,255,0.05); color: var(--text-muted);">
                </div>
                <div class="form-group">
                    <label>Capacity (W)</label>
                    <input type="number" step="1" class="array-capacity" value="${initialCapacity}" readonly style="background: rgba(255,255,255,0.05); color: var(--text-muted);">
                </div>
                <div class="form-group">
                    <label>Tilt (°)<span class="tooltip-icon" data-tooltip="Panel tilt angle relative to horizontal (0° flat, 90° vertical roof/wall).">?</span></label>
                    <input type="number" step="0.1" class="array-tilt" value="${array.tilt !== undefined ? array.tilt : 20.0}">
                </div>
                <div class="form-group">
                    <label>Azimuth (°)<span class="tooltip-icon" data-tooltip="Panel compass orientation heading (0° North, 90° East, 180° South, 270° West).">?</span></label>
                    <input type="number" step="0.1" class="array-azimuth" value="${array.azimuth !== undefined ? array.azimuth : 0.0}">
                </div>
            </div>
        </div>
 
        <!-- SUB-PANEL 2: Panel Details -->
        <div class="pv-sub-panel" style="background: rgba(255, 255, 255, 0.015); border: 1px solid rgba(255, 255, 255, 0.03); border-radius: 8px; padding: 15px; margin-bottom: 5px;">
            <div style="font-weight: 600; font-size: 0.95em; color: var(--accent); margin-bottom: 12px; border-bottom: 1px solid rgba(255,255,255,0.05); padding-bottom: 6px;">2. Panel & Installation Details</div>
            <div style="display: grid; grid-template-columns: 1fr 1fr; gap: 15px;">
                <div class="form-group">
                    <label>Panel Brand<span class="tooltip-icon" data-tooltip="Solar panel manufacturer or brand name (e.g. JinkoSolar, Trina, Canadian Solar).">?</span></label>
                    <input type="text" class="array-brand" value="${escapeHtml(array.brand || '')}" placeholder="e.g. JinkoSolar">
                </div>
                <div class="form-group">
                    <label>Panel Model<span class="tooltip-icon" data-tooltip="Solar panel model designation string (e.g. Tiger Neo 440W).">?</span></label>
                    <input type="text" class="array-model" value="${escapeHtml(array.model || '')}" placeholder="e.g. Tiger Neo">
                </div>
                <div class="form-group">
                    <label>Installation Date<span class="tooltip-icon" data-tooltip="Commissioning or installation date for tracking panel age degradation.">?</span></label>
                    <input type="date" class="array-install-date" value="${escapeHtml(array["installation-date"] || array.installation_date || '')}">
                </div>
                <div class="form-group">
                    <label>Panel Quantity<span class="tooltip-icon" data-tooltip="Total panel count computed from Series Modules × Parallel Strings.">?</span></label>
                    <input type="number" class="array-quantity" value="${initialQuantity}" placeholder="Calculated" readonly style="background: rgba(255,255,255,0.05); color: var(--text-muted);">
                </div>
            </div>
        </div>
 
        <!-- SUB-PANEL 3: Electrical Specs -->
        <div class="pv-sub-panel" style="background: rgba(255, 255, 255, 0.015); border: 1px solid rgba(255, 255, 255, 0.03); border-radius: 8px; padding: 15px;">
            <div style="font-weight: 600; font-size: 0.95em; color: var(--accent); margin-bottom: 12px; border-bottom: 1px solid rgba(255,255,255,0.05); padding-bottom: 6px;">3. Electrical Specifications & Temperature Coefficients</div>
            <div style="display: grid; grid-template-columns: 1fr 1fr; gap: 15px;">
                <div class="form-group">
                    <label>Series Modules (Qty)<span class="tooltip-icon" data-tooltip="Number of solar panels wired in series on this string.">?</span></label>
                    <input type="number" class="array-series" value="${array["series-modules"] || array.series_modules || ''}" placeholder="e.g. 10" oninput="updateCalculatedCapacityFromCard(this.closest('.pv-array-card'))">
                </div>
                <div class="form-group">
                    <label>Parallel Strings (Qty)<span class="tooltip-icon" data-tooltip="Number of parallel string branches connected to this MPPT input.">?</span></label>
                    <input type="number" class="array-parallel" value="${array["parallel-strings"] || array.parallel_strings || ''}" placeholder="e.g. 1" oninput="updateCalculatedCapacityFromCard(this.closest('.pv-array-card'))">
                </div>
                <div class="form-group">
                    <label>Open Circuit Voltage Voc (V)<span class="tooltip-icon" data-tooltip="Single panel open circuit voltage rating (Voc) at STC.">?</span></label>
                    <input type="number" step="0.01" class="array-voc" value="${array.voc || ''}" placeholder="e.g. 39.38">
                </div>
                <div class="form-group">
                    <label>Short Circuit Current Isc (A)<span class="tooltip-icon" data-tooltip="Single panel short circuit current rating (Isc) at STC.">?</span></label>
                    <input type="number" step="0.01" class="array-isc" value="${array.isc || ''}" placeholder="e.g. 13.86">
                </div>
                <div class="form-group">
                    <label>Max Power Voltage Vmp (V)<span class="tooltip-icon" data-tooltip="Single panel maximum power point voltage rating (Vmp) at STC.">?</span></label>
                    <input type="number" step="0.01" class="array-vmp" value="${array.vmp || ''}" placeholder="e.g. 32.81" oninput="updateCalculatedCapacityFromCard(this.closest('.pv-array-card'))">
                </div>
                <div class="form-group">
                    <label>Max Power Current Imp (A)<span class="tooltip-icon" data-tooltip="Single panel maximum power point current rating (Imp) at STC.">?</span></label>
                    <input type="number" step="0.01" class="array-imp" value="${array.imp || ''}" placeholder="e.g. 13.41" oninput="updateCalculatedCapacityFromCard(this.closest('.pv-array-card'))">
                </div>
                <div class="form-group">
                    <label>Temp Coeff Voc (%/°C)<span class="tooltip-icon" data-tooltip="Temperature coefficient of open circuit voltage in % per degree Celsius.">?</span></label>
                    <input type="number" step="0.001" class="array-coeff-voc" value="${array["temp-coeff-voc"] || array.temp_coeff_voc || ''}" placeholder="e.g. -0.25">
                </div>
                <div class="form-group">
                    <label>Temp Coeff Isc (%/°C)<span class="tooltip-icon" data-tooltip="Temperature coefficient of short circuit current in % per degree Celsius.">?</span></label>
                    <input type="number" step="0.001" class="array-coeff-isc" value="${array["temp-coeff-isc"] || array.temp_coeff_isc || ''}" placeholder="e.g. 0.045">
                </div>
                <div class="form-group">
                    <label>Temp Coeff Pmax (%/°C)<span class="tooltip-icon" data-tooltip="Temperature coefficient of maximum power in % per degree Celsius.">?</span></label>
                    <input type="number" step="0.001" class="array-coeff-pmax" value="${array["temp-coeff-pmax"] || array.temp_coeff_pmax || ''}" placeholder="e.g. -0.30">
                </div>
                <div class="form-group" style="visibility: hidden; pointer-events: none;">
                    <label>Spacer</label>
                    <input type="text">
                </div>
            </div>
        </div>
    `;
    container.appendChild(card);
}

function shouldShowPvArray(config, inverterName, pvString) {
    if (config["Solax-BatteryControl"] && config["Solax-BatteryControl"].inverter) {
        const inv = config["Solax-BatteryControl"].inverter[inverterName];
        if (inv && (inv["no-pv"] || inv.no_pv)) {
            return false;
        }
    }
    
    // MQTTInverter drivers: check if PV string has no topic configured
    if (config.MQTTInverter) {
        const inv = config.MQTTInverter[inverterName] || (config.MQTTInverter.inverters_config && config.MQTTInverter.inverters_config[inverterName]);
        if (inv) {
            if (pvString === 'PV1' && !inv.topic_pv1_power && !inv["topic-pv1-power"]) {
                return false;
            }
            if (pvString === 'PV2' && !inv.topic_pv2_power && !inv["topic-pv2-power"]) {
                return false;
            }
        }
    }
    return true;
}

function isNoPvInverter(inverterName, config) {
    if (!config) return false;
    const batCtrl = config["Solax-BatteryControl"];
    if (batCtrl && batCtrl.inverter && inverterName) {
        const inv = batCtrl.inverter[inverterName];
        if (inv && (inv["no-pv"] || inv.no_pv)) {
            return true;
        }
    }
    return false;
}

function getInverterFromTopicOrName(str, config) {
    if (!config || !str) return null;
    const definedInverters = getDefinedInverters(config);
    const lowerStr = str.toLowerCase();
    for (const inv of definedInverters) {
        const lowerInv = inv.toLowerCase();
        if (lowerStr.includes(lowerInv)) {
            const idx = lowerStr.indexOf(lowerInv);
            const charBefore = idx > 0 ? lowerStr[idx - 1] : ' ';
            const charAfter = idx + lowerInv.length < lowerStr.length ? lowerStr[idx + lowerInv.length] : ' ';
            if (!/[a-z0-9]/.test(charBefore) && !/[a-z0-9]/.test(charAfter)) {
                return inv;
            }
        }
    }
    return null;
}

function isTopicDisabledByNoPv(topic, config) {
    const cfg = config || (typeof currentConfig !== 'undefined' ? currentConfig : null);
    const invName = getInverterFromTopicOrName(topic, cfg);
    if (invName) {
        return isNoPvInverter(invName, cfg);
    }
    return false;
}

function getInverterCapacityKwh(invName, config) {
    if (!invName) return null;
    if (typeof lastStatusData !== 'undefined' && lastStatusData && lastStatusData.inverters && lastStatusData.inverters[invName]) {
        const calcCap = lastStatusData.inverters[invName].calculated_battery_capacity;
        if (calcCap !== undefined && calcCap !== null && !isNaN(calcCap) && calcCap > 0) {
            return calcCap;
        }
    }
    const cfg = config || (typeof currentConfig !== 'undefined' ? currentConfig : null);
    if (cfg && cfg["Solax-BatteryControl"] && cfg["Solax-BatteryControl"].inverter) {
        const invCfg = cfg["Solax-BatteryControl"].inverter[invName];
        if (invCfg) {
            const cap = invCfg["battery-capacity"] !== undefined ? invCfg["battery-capacity"] : invCfg["battery_capacity"];
            if (cap !== undefined && cap !== null && !isNaN(cap) && cap > 0) {
                return parseFloat(cap);
            }
        }
    }
    return null;
}

function getDefinedInverters(config) {
    const list = new Set();
    const cfg = config || (typeof currentConfig !== 'undefined' ? currentConfig : {});
    if (cfg) {
        const batCtrl = cfg["Solax-BatteryControl"] || cfg["solax-battery-control"] || cfg.battery_control;
        if (batCtrl && batCtrl.inverter) {
            Object.keys(batCtrl.inverter).forEach(k => list.add(k));
        }
        ['MQTTInverter', 'mqtt-inverter', 'Solax-Modbus', 'solax-modbus', 'Solax-G3-Modbus', 'solax-g3-modbus', 'Solax-G4-Modbus', 'solax-g4-modbus', 'Solax-Wifi', 'solax-wifi'].forEach(secKey => {
            if (cfg[secKey] && cfg[secKey].inverters && Array.isArray(cfg[secKey].inverters)) {
                cfg[secKey].inverters.forEach(k => list.add(k));
            }
        });
    }
    if (typeof lastStatusData !== 'undefined' && lastStatusData && lastStatusData.inverters) {
        Object.keys(lastStatusData.inverters).forEach(k => list.add(k));
    }
    return Array.from(list).sort((a, b) => a.localeCompare(b, undefined, {numeric: true, sensitivity: 'base'}));
}

function getChartTopicsToFetch(config) {
    const cfg = config || (typeof currentConfig !== 'undefined' ? currentConfig : null);
    const topics = new Set();
    const invList = getDefinedInverters(cfg || {});

    invList.forEach(inv => {
        topics.add(`${inv}/PV1 Power`);
        topics.add(`${inv}/PV2 Power`);
        topics.add(`${inv}/PV Power`);
        topics.add(`${inv}/Solar Power`);
        topics.add(`${inv}/Battery Capacity`);
        topics.add(`${inv}/Battery SOC`);
        topics.add(`${inv}/SOC`);
        topics.add(`${inv}/Battery Power`);
        topics.add(`${inv}/Grid Power`);
        topics.add(`${inv}/Grid Power (P1)`);
        topics.add(`${inv}/Grid Power (P2)`);
        topics.add(`${inv}/Grid Power (P3)`);
        topics.add(`${inv}/Measured Power`);
    });

    topics.add('MainsMeter/Total active power');
    topics.add('aggregate/Usage');
    topics.add('sensors/aggregate/Usage');

    return Array.from(topics);
}

function copyPvArraySpecs(btn) {
    const card = btn.closest('.pv-array-card');
    const currentName = card.querySelector('.array-name').value.trim();
    let otherName = '';
    if (currentName.endsWith(' PV1')) {
        otherName = currentName.replace(' PV1', ' PV2');
    } else if (currentName.endsWith(' PV2')) {
        otherName = currentName.replace(' PV2', ' PV1');
    }
    
    if (!otherName) return;
    
    const cards = document.querySelectorAll('.pv-array-card');
    let otherCard = null;
    for (const c of cards) {
        if (c.querySelector('.array-name').value.trim() === otherName) {
            otherCard = c;
            break;
        }
    }
    
    if (!otherCard) {
        alert(`Could not find the other channel card (${otherName}) to copy from.`);
        return;
    }
    
    const fields = [
        '.array-tilt',
        '.array-azimuth',
        '.array-brand',
        '.array-model',
        '.array-install-date',
        '.array-series',
        '.array-parallel',
        '.array-voc',
        '.array-isc',
        '.array-vmp',
        '.array-imp',
        '.array-coeff-voc',
        '.array-coeff-isc',
        '.array-coeff-pmax'
    ];
    
    fields.forEach(f => {
        const src = otherCard.querySelector(f);
        const dst = card.querySelector(f);
        if (src && dst) {
            dst.value = src.value;
        }
    });
    
    updateCalculatedCapacityFromCard(card);
}

function clearPvArraySpecs(btn) {
    const card = btn.closest('.pv-array-card');
    card.querySelector('.array-brand').value = '';
    card.querySelector('.array-model').value = '';
    card.querySelector('.array-install-date').value = '';
    card.querySelector('.array-quantity').value = '';
    card.querySelector('.array-series').value = '';
    card.querySelector('.array-parallel').value = '';
    card.querySelector('.array-voc').value = '';
    card.querySelector('.array-isc').value = '';
    card.querySelector('.array-vmp').value = '';
    card.querySelector('.array-imp').value = '';
    card.querySelector('.array-coeff-voc').value = '';
    card.querySelector('.array-coeff-isc').value = '';
    card.querySelector('.array-coeff-pmax').value = '';
    card.querySelector('.array-capacity').value = '3000';
}

function updateCalculatedCapacityFromCard(card) {
    const series = parseInt(card.querySelector('.array-series').value) || 0;
    const parallel = parseInt(card.querySelector('.array-parallel').value) || 0;
    const qty = series * parallel;
    
    const qtyInput = card.querySelector('.array-quantity');
    if (qtyInput) {
        qtyInput.value = qty > 0 ? qty : '';
    }
    
    const vmp = parseFloat(card.querySelector('.array-vmp').value) || 0.0;
    const imp = parseFloat(card.querySelector('.array-imp').value) || 0.0;
    const capInput = card.querySelector('.array-capacity');
    if (capInput && qty > 0 && vmp > 0 && imp > 0) {
        capInput.value = Math.round(qty * vmp * imp);
    }
}


async function inferOrientation(name, btn) {
    const originalText = btn.innerText;
    btn.innerText = "Calculating...";
    btn.disabled = true;
    const parts = name.split(' ');
    if (parts.length < 2) {
        alert("Invalid array name format.");
        btn.innerText = originalText;
        btn.disabled = false;
        return;
    }
    const inverter = parts[0];
    const pvString = parts[1];
    const lat = parseFloat(document.getElementById('location-lat').value);
    const lon = parseFloat(document.getElementById('location-lon').value);
    if (isNaN(lat) || isNaN(lon)) {
        alert("Please configure Latitude and Longitude coordinates before running orientation inference.");
        btn.innerText = originalText;
        btn.disabled = false;
        return;
    }
    try {
        const resp = await fetch('/api/location/infer-orientation', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({
                inverter: inverter,
                string: pvString,
                latitude: lat,
                longitude: lon
            })
        });
        if (resp.ok) {
            const result = await resp.json();
            const card = btn.closest('.pv-array-card');
            card.querySelector('.array-tilt').value = result.tilt;
            card.querySelector('.array-azimuth').value = result.azimuth;
            alert(`Inference completed!\nEstimated Tilt: ${result.tilt}°\nEstimated Azimuth: ${result.azimuth}°\nCorrelation score: ${result.correlation.toFixed(3)}`);
        } else {
            const err = await resp.text();
            alert(`Inference failed: ${err}`);
        }
    } catch (e) {
        alert(`Network error running inference: ${e}`);
    } finally {
        btn.innerText = originalText;
        btn.disabled = false;
    }
}

// Parsing comma lists
function parseCommaList(val) {
    if (!val.trim()) return [];
    return val.split(',').map(s => s.trim()).filter(s => s.length > 0);
}

// Saving config JSON
async function saveConfiguration() {
    const cfg = {
        History: {
            enabled: document.getElementById('history-enabled').checked,
            "flush-interval-mins": parseInt(document.getElementById('history-flush-interval').value) || 30,
            "retention-days": parseInt(document.getElementById('history-retention-days').value) || 365
        },
        MQTT: {
            enabled: document.getElementById('mqtt-enable').checked,
            broker: document.getElementById('mqtt-broker').value,
            port: parseInt(document.getElementById('mqtt-port').value) || 1883,
            "base-topic": document.getElementById('mqtt-base').value || "sensors",
            username: document.getElementById('mqtt-username').value || null,
            password: document.getElementById('mqtt-password').value || null,
            "home-assistant-discovery": document.getElementById('mqtt-ha-discovery').checked,
            "home-assistant-prefix": document.getElementById('mqtt-ha-prefix').value || "homeassistant"
        }
    };

    let wifiConfig = null;
    let modbusConfig = null;
    let g3Config = null;
    let g4Config = null;
    let sdmConfig = null;
    let dtsuConfig = null;
    let mqttMeterConfig = null;
    let mqttInverterConfig = null;

    document.querySelectorAll('.driver-card').forEach(card => {
        const type = card.getAttribute('data-driver-type');
        if (type === 'Solax-Wifi') {
            const host = card.querySelector('.driver-wifi-host').value.trim();
            const poll = parseInt(card.querySelector('.driver-wifi-poll').value) || 10;
            const timeout = parseFloat(card.querySelector('.driver-wifi-timeout').value) || 5;
            if (host) {
                if (!wifiConfig) {
                    wifiConfig = {
                        "poll-period": poll,
                        timeout: timeout,
                        inverters: []
                    };
                }
                wifiConfig.inverters.push(host);
            }
        } else if (type === 'Solax-Modbus') {
            const name = card.querySelector('.driver-modbus-name').value.trim();
            const host = card.querySelector('.driver-modbus-host').value.trim();
            const poll = parseInt(card.querySelector('.driver-modbus-poll').value) || 10;
            const timeout = parseFloat(card.querySelector('.driver-modbus-timeout').value) || 5;
            const pwdVal = card.querySelector('.driver-modbus-password').value.trim();
            const pwd = pwdVal ? parseInt(pwdVal) : null;
            const avg = parseInt(card.querySelector('.driver-modbus-avg').value) || 30;
            if (name && host) {
                if (!modbusConfig) {
                    modbusConfig = {
                        "poll-period": poll,
                        timeout: timeout,
                        "installer-password": pwd,
                        "power-budget-avg-samples": avg,
                        inverters: [],
                        hostnames: []
                    };
                }
                modbusConfig.inverters.push(name);
                modbusConfig.hostnames.push(host);
            }
        } else if (type === 'Solax-G3-Modbus' || type === 'Solax-G4-Modbus') {
            const name = card.querySelector('.driver-g3g4-name').value.trim();
            const host = card.querySelector('.driver-g3g4-host').value.trim();
            const poll = parseInt(card.querySelector('.driver-g3g4-poll').value) || 1;
            const timeout = parseFloat(card.querySelector('.driver-g3g4-timeout').value) || 5;
            const pwdVal = card.querySelector('.driver-g3g4-password').value.trim();
            const pwd = pwdVal ? parseInt(pwdVal) : null;
            const avg = parseInt(card.querySelector('.driver-g3g4-avg').value) || 30;
            if (name && host) {
                let targetCfg = type === 'Solax-G3-Modbus' ? g3Config : g4Config;
                if (!targetCfg) {
                    targetCfg = {
                        "poll-period": poll,
                        timeout: timeout,
                        "installer-password": pwd,
                        "power-budget-avg-samples": avg,
                        inverters: [],
                        hostnames: []
                    };
                    if (type === 'Solax-G3-Modbus') g3Config = targetCfg;
                    else g4Config = targetCfg;
                }
                targetCfg.inverters.push(name);
                targetCfg.hostnames.push(host);
            }
        } else if (type === 'SDM630Modbusv2') {
            const port = card.querySelector('.driver-sdm-port').value.trim();
            const poll = parseInt(card.querySelector('.driver-sdm-poll').value) || 1;
            const extPollInput = card.querySelector('.driver-sdm-ext-poll');
            const extPoll = extPollInput ? parseFloat(extPollInput.value) || 60 : 60;
            const timeout = parseFloat(card.querySelector('.driver-sdm-timeout').value) || 1;
            const baud = parseInt(card.querySelector('.driver-sdm-baud').value) || 38400;
            const parity = card.querySelector('.driver-sdm-parity').value;
            const stop = parseInt(card.querySelector('.driver-sdm-stop').value) || 1;
            const watchdogInput = card.querySelector('.driver-sdm-watchdog');
            const watchdog = watchdogInput && watchdogInput.value ? parseInt(watchdogInput.value) : null;
            if (port) {
                if (!sdmConfig) {
                    sdmConfig = {
                        "poll-period": poll,
                        "extended-poll-period": extPoll,
                        timeout: timeout,
                        baud: baud,
                        parity: parity,
                        stopbits: stop,
                        ports: []
                    };
                }
                if (watchdog !== null && !isNaN(watchdog)) {
                    sdmConfig["watchdog-timeout"] = watchdog;
                }
                sdmConfig.ports.push(port);
            }
        } else if (type === 'DTSU666') {
            const port = card.querySelector('.driver-dtsu-port').value.trim();
            const poll = parseInt(card.querySelector('.driver-dtsu-poll').value) || 1;
            const timeout = parseFloat(card.querySelector('.driver-dtsu-timeout').value) || 1;
            const baud = parseInt(card.querySelector('.driver-dtsu-baud').value) || 9600;
            const parity = card.querySelector('.driver-dtsu-parity').value;
            const stop = parseInt(card.querySelector('.driver-dtsu-stop').value) || 1;
            const watchdogInput = card.querySelector('.driver-dtsu-watchdog');
            const watchdog = watchdogInput && watchdogInput.value ? parseInt(watchdogInput.value) : null;
            if (port) {
                if (!dtsuConfig) {
                    dtsuConfig = {
                        "poll-period": poll,
                        timeout: timeout,
                        baud: baud,
                        parity: parity,
                        stopbits: stop,
                        ports: []
                    };
                }
                if (watchdog !== null && !isNaN(watchdog)) {
                    dtsuConfig["watchdog-timeout"] = watchdog;
                }
                dtsuConfig.ports.push(port);
            }
        } else if (type === 'MQTTPowerMeter') {
            const name = card.querySelector('.driver-mqtt-meter-name').value.trim();
            const poll = parseInt(card.querySelector('.driver-mqtt-meter-poll').value) || 10;
            const broker = card.querySelector('.driver-mqtt-meter-broker').value.trim();
            const port = parseInt(card.querySelector('.driver-mqtt-meter-port').value) || 1883;
            const user = card.querySelector('.driver-mqtt-meter-user').value.trim() || null;
            const pass = card.querySelector('.driver-mqtt-meter-pass').value.trim() || null;
            const topicTotal = card.querySelector('.driver-mqtt-meter-topic-total').value.trim() || null;
            const topicP1 = card.querySelector('.driver-mqtt-meter-topic-p1').value.trim() || null;
            const topicP2 = card.querySelector('.driver-mqtt-meter-topic-p2').value.trim() || null;
            const topicP3 = card.querySelector('.driver-mqtt-meter-topic-p3').value.trim() || null;
            const watchdogInput = card.querySelector('.driver-mqtt-meter-watchdog');
            const watchdog = watchdogInput && watchdogInput.value ? parseInt(watchdogInput.value) : null;
            if (name && broker) {
                if (!mqttMeterConfig) {
                    mqttMeterConfig = {
                        "poll-period": poll,
                        meters: []
                    };
                }
                mqttMeterConfig.meters.push(name);
                mqttMeterConfig[name] = {
                    broker: broker,
                    port: port,
                    username: user,
                    password: pass,
                    topic_total: topicTotal,
                    topic_phase1: topicP1,
                    topic_phase2: topicP2,
                    topic_phase3: topicP3
                };
                if (watchdog !== null && !isNaN(watchdog)) {
                    mqttMeterConfig[name]["watchdog-timeout"] = watchdog;
                }
            }
        } else if (type === 'MQTTInverter') {
            const getStr = (cls) => {
                const el = card.querySelector(cls);
                if (!el) return null;
                const v = el.value.trim();
                return v === "" ? null : v;
            };
            const name = getStr('.driver-mqtt-inv-name');
            const broker = getStr('.driver-mqtt-inv-broker');
            const portEl = card.querySelector('.driver-mqtt-inv-port');
            const port = portEl ? (parseInt(portEl.value) || 1883) : 1883;
            const user = getStr('.driver-mqtt-inv-user');
            const pass = getStr('.driver-mqtt-inv-pass');
            const topicPV1Power = getStr('.driver-mqtt-inv-topic-pv1-power');
            const topicPV2Power = getStr('.driver-mqtt-inv-topic-pv2-power');
            const topicPV1Volt = getStr('.driver-mqtt-inv-topic-pv1-voltage');
            const topicPV2Volt = getStr('.driver-mqtt-inv-topic-pv2-voltage');
            const topicPV1Curr = getStr('.driver-mqtt-inv-topic-pv1-current');
            const topicPV2Curr = getStr('.driver-mqtt-inv-topic-pv2-current');
            const topicGridVolt = getStr('.driver-mqtt-inv-topic-grid-voltage');
            const topicGridCurr = getStr('.driver-mqtt-inv-topic-grid-current');
            const topicGridPow = getStr('.driver-mqtt-inv-topic-grid-power');
            const topicFreq = getStr('.driver-mqtt-inv-topic-frequency');
            const topicTemp = getStr('.driver-mqtt-inv-topic-temperature');
            const topicEnergyToday = getStr('.driver-mqtt-inv-topic-energy-today');
            const topicEnergyTotal = getStr('.driver-mqtt-inv-topic-energy-total');
            const topicBatCap = getStr('.driver-mqtt-inv-topic-battery-capacity');
            const topicBatPow = getStr('.driver-mqtt-inv-topic-battery-power');

            if (name) {
                if (!mqttInverterConfig) {
                    mqttInverterConfig = {
                        inverters: []
                    };
                }
                mqttInverterConfig.inverters.push(name);
                mqttInverterConfig[name] = {
                    broker: broker,
                    port: port,
                    username: user,
                    password: pass,
                    topic_pv1_power: topicPV1Power,
                    topic_pv2_power: topicPV2Power,
                    topic_pv1_voltage: topicPV1Volt,
                    topic_pv2_voltage: topicPV2Volt,
                    topic_pv1_current: topicPV1Curr,
                    topic_pv2_current: topicPV2Curr,
                    topic_grid_voltage: topicGridVolt,
                    topic_grid_current: topicGridCurr,
                    topic_grid_power: topicGridPow,
                    topic_frequency: topicFreq,
                    topic_temperature: topicTemp,
                    topic_energy_today: topicEnergyToday,
                    topic_energy_total: topicEnergyTotal,
                    topic_battery_capacity: topicBatCap,
                    topic_battery_power: topicBatPow
                };
            }
        }
    });

    cfg["Solax-Wifi"] = wifiConfig;
    cfg["Solax-Modbus"] = modbusConfig;
    cfg["Solax-G3-Modbus"] = g3Config;
    cfg["Solax-G4-Modbus"] = g4Config;
    cfg.SDM630Modbusv2 = sdmConfig;
    cfg.DTSU666 = dtsuConfig;
    cfg.MQTTPowerMeter = mqttMeterConfig;
    cfg.MQTTInverter = mqttInverterConfig;

    // Battery Control
    if (document.getElementById('battery-enable').checked) {
        const globalHystVal = parseInt(document.getElementById('battery-hysteresis').value);
        const autoMarginVal = parseFloat(document.getElementById('battery-auto-margin').value);
        const cycleCostVal = parseFloat(document.getElementById('battery-cycle-cost').value);
        const forecastSafetyVal = parseFloat(document.getElementById('battery-forecast-safety').value);
        cfg["Solax-BatteryControl"] = {
            source: document.getElementById('battery-source').value || null,
            timezone: document.getElementById('battery-tz').value || "UTC",
            "grid-target": parseFloat(document.getElementById('battery-grid-target').value) || 0.0,
            "initial-mode": document.getElementById('battery-init-mode').value || "Auto",
            "linked-batteries": document.getElementById('battery-linked').checked,
            "min-charge-hysteresis": isNaN(globalHystVal) ? null : globalHystVal,
            "auto-cost-margin": isNaN(autoMarginVal) ? null : autoMarginVal,
            "cycle-cost-cents": isNaN(cycleCostVal) ? null : cycleCostVal,
            "forecast-soc-enabled": document.getElementById('battery-forecast-soc').checked,
            "forecast-solar-safety-factor": isNaN(forecastSafetyVal) ? null : forecastSafetyVal,
            inverter: {},
            period: {}
        };

        // Compile inverters
        document.querySelectorAll('.inverter-constraint-card').forEach(card => {
            const name = card.querySelector('.inv-name').value.trim();
            if (name) {
                cfg["Solax-BatteryControl"].inverter[name] = {
                    phase: parseInt(card.querySelector('.inv-phase').value) || 1,
                    "max-charge": parseFloat(card.querySelector('.inv-max-charge').value) || 2000.0,
                    "max-discharge": parseFloat(card.querySelector('.inv-max-discharge').value) || 2000.0,
                    "battery-capacity": parseFloat(card.querySelector('.inv-battery-capacity').value) || 0.0,
                    "max-charge-pct": parseInt(card.querySelector('.inv-max-charge-pct').value) || 100,
                    "min-charge-pct": parseInt(card.querySelector('.inv-min-charge-pct').value) || 10,
                    "use-total-power": card.querySelector('.inv-use-total').checked,
                    "control-grid-power": card.querySelector('.inv-grid-control').checked,
                    "no-pv": card.querySelector('.inv-no-pv').checked
                };
            }
        });

        document.querySelectorAll('.period-card').forEach(card => {
            const pName = card.querySelector('.period-name').value.trim();
            const forceVal = parseFloat(card.querySelector('.period-force-discharge').value);
            const periodHystVal = parseInt(card.querySelector('.period-min-charge-hysteresis').value);
            if (pName) {
                cfg["Solax-BatteryControl"].period[pName] = {
                    start: card.querySelector('.period-start').value.trim() || "00:00:00",
                    end: card.querySelector('.period-end').value.trim() || "23:59:59",
                    "min-charge": parseInt(card.querySelector('.period-min-charge').value) || 20,
                    "grid-charge": card.querySelector('.period-grid-charge').checked,
                    "force-discharge": isNaN(forceVal) ? null : forceVal,
                    grace: card.querySelector('.period-grace').checked,
                    "prefer-battery": card.querySelector('.period-prefer-battery').checked,
                    "ignore-cost-margin": card.querySelector('.period-ignore-cost-margin') ? card.querySelector('.period-ignore-cost-margin').checked : false,
                    "min-charge-hysteresis": isNaN(periodHystVal) ? null : periodHystVal
                };
            }
        });

        // Compile Tariff
        const tType = document.getElementById('tariff-type').value;
        if (tType === 'flat') {
            cfg["Solax-BatteryControl"].tariff = {
                type: 'flat',
                "import-rate": parseFloat(document.getElementById('flat-import-rate').value) || 0.0,
                "export-rate": parseFloat(document.getElementById('flat-export-rate').value) || 0.0
            };
        } else if (tType === 'tou') {
            const periods = [];
            document.querySelectorAll('.tariff-tou-period-card').forEach(card => {
                const name = card.querySelector('.tariff-period-name').value.trim();
                if (name) {
                    periods.push({
                        name: name,
                        start: card.querySelector('.tariff-period-start').value.trim() || "00:00:00",
                        end: card.querySelector('.tariff-period-end').value.trim() || "23:59:59",
                        "import-rate": parseFloat(card.querySelector('.tariff-period-import').value) || 0.0,
                        "export-rate": parseFloat(card.querySelector('.tariff-period-export').value) || 0.0
                    });
                }
            });
            cfg["Solax-BatteryControl"].tariff = {
                type: 'tou',
                periods: periods
            };
        } else if (tType === 'amber') {
            const apiUrlVal = document.getElementById('amber-api-url').value.trim();
            const reserveSocRaw = document.getElementById('amber-high-price-reserve-soc').value.trim();
            const floorRaw = document.getElementById('amber-high-price-floor').value.trim();
            const solarStartRaw = document.getElementById('amber-solar-generation-start').value.trim();
            cfg["Solax-BatteryControl"].tariff = {
                type: 'amber',
                "api-key": document.getElementById('amber-api-key').value.trim(),
                "api-url": apiUrlVal || null,
                "negative-export-prevent": document.getElementById('amber-neg-export-prevent').checked,
                "low-price-charge": document.getElementById('amber-low-price-charge').checked,
                "low-price-threshold": parseFloat(document.getElementById('amber-low-price-threshold').value) || 0.0,
                "high-price-discharge": document.getElementById('amber-high-price-discharge').checked,
                "high-price-threshold": parseFloat(document.getElementById('amber-high-price-threshold').value) || 0.0,
                "high-price-dynamic": document.getElementById('amber-high-price-dynamic').checked,
                "high-price-reserve-soc": reserveSocRaw !== '' ? parseInt(reserveSocRaw, 10) : null,
                "high-price-floor": floorRaw !== '' ? parseFloat(floorRaw) : null,
                "solar-generation-start": solarStartRaw !== '' ? (solarStartRaw.length === 5 ? solarStartRaw + ':00' : solarStartRaw) : null
            };
        } else {
            cfg["Solax-BatteryControl"].tariff = null;
        }

        // Compile Demand Settings
        const dStart = document.getElementById('demand-start').value.trim();
        const dEnd = document.getElementById('demand-end').value.trim();
        const dRateRaw = document.getElementById('demand-rate').value.trim();
        const dRate = parseFloat(dRateRaw);
        if (dStart && dEnd && !isNaN(dRate)) {
            cfg["Solax-BatteryControl"].demand = {
                start: dStart,
                end: dEnd,
                rate: dRate
            };
        } else {
            cfg["Solax-BatteryControl"].demand = null;
        }
    } else {
        cfg["Solax-BatteryControl"] = null;
    }

    // EmonCMS
    if (document.getElementById('emon-enable').checked) {
        cfg.emoncms = {
            server: document.getElementById('emon-server').value,
            timeout: parseFloat(document.getElementById('emon-timeout').value) || 5,
            api_key: document.getElementById('emon-api').value
        };
    } else {
        cfg.emoncms = null;
    }

    // InfluxDB
    if (document.getElementById('influx-enable').checked) {
        cfg.influx = {
            influx_url: document.getElementById('influx-url').value,
            influx_database: document.getElementById('influx-db').value,
            influx_measurement: document.getElementById('influx-measurement').value,
            influx_retention_policy: document.getElementById('influx-rp').value || "autogen",
            influx_user: document.getElementById('influx-user').value,
            influx_pass: document.getElementById('influx-pass').value
        };
    } else {
        cfg.influx = null;
    }

    // Telemetry History
    const histEnabledEl = document.getElementById('history-enabled');
    if (histEnabledEl) {
        cfg.History = {
            enabled: histEnabledEl.checked,
            "flush-interval-mins": parseInt(document.getElementById('history-flush-interval').value) || 30,
            "retention-days": parseInt(document.getElementById('history-retention-days').value) || 365
        };
    }

    // Location
    const latVal = document.getElementById('location-lat').value.trim();
    const lonVal = document.getElementById('location-lon').value.trim();
    if (latVal !== "" || lonVal !== "") {
        cfg.Location = {
            latitude: parseFloat(latVal) || 0.0,
            longitude: parseFloat(lonVal) || 0.0,
            arrays: Array.from(document.querySelectorAll('.pv-array-card')).map(card => {
                const getFloat = (cls) => {
                    const el = card.querySelector(cls);
                    if (!el) return null;
                    const val = parseFloat(el.value);
                    return isNaN(val) ? null : val;
                };
                const getInt = (cls) => {
                    const el = card.querySelector(cls);
                    if (!el) return null;
                    const val = parseInt(el.value);
                    return isNaN(val) ? null : val;
                };
                const getString = (cls) => {
                    const el = card.querySelector(cls);
                    if (!el) return null;
                    const val = el.value.trim();
                    return val === "" ? null : val;
                };
                return {
                    name: card.querySelector('.array-name').value.trim(),
                    "capacity-w": getFloat('.array-capacity') || parseFloat(card.querySelector('.array-capacity').value) || 3000.0,
                    tilt: parseFloat(card.querySelector('.array-tilt').value) || 0.0,
                    azimuth: parseFloat(card.querySelector('.array-azimuth').value) || 0.0,
                    brand: getString('.array-brand'),
                    model: getString('.array-model'),
                    "installation-date": getString('.array-install-date'),
                    "series-modules": getInt('.array-series'),
                    "parallel-strings": getInt('.array-parallel'),
                    voc: getFloat('.array-voc'),
                    isc: getFloat('.array-isc'),
                    vmp: getFloat('.array-vmp'),
                    imp: getFloat('.array-imp'),
                    "temp-coeff-voc": getFloat('.array-coeff-voc'),
                    "temp-coeff-isc": getFloat('.array-coeff-isc'),
                    "temp-coeff-pmax": getFloat('.array-coeff-pmax')
                };
            }).filter(a => a.name)
        };
    } else {
        cfg.Location = null;
    }

    try {
        const resp = await fetch('/api/config', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify(cfg)
        });
        if (resp.ok) {
            showApplySavedFeedback();
            currentConfig = cfg;
            await loadConfig();
        } else {
            const err = await resp.text();
            alert(`Failed to apply configuration: ${err}`);
        }
    } catch (e) {
        alert(`Network error saving configuration: ${e}`);
    }
}

let applySavedTimeout = null;

function showApplySavedFeedback() {
    const applyBtn = document.getElementById('btn-apply-changes') || document.querySelector('.btn-apply');
    if (!applyBtn) return;

    if (applySavedTimeout) {
        clearTimeout(applySavedTimeout);
        applySavedTimeout = null;
    }

    applyBtn.innerText = 'Saved';
    applyBtn.classList.add('saved');
    applyBtn.classList.remove('fading');

    applySavedTimeout = setTimeout(() => {
        applyBtn.classList.add('fading');
        setTimeout(() => {
            applyBtn.innerText = 'Apply Changes';
            applyBtn.classList.remove('saved', 'fading');
        }, 300);
    }, 2500);
}

function triggerImportConfig() {
    document.getElementById('import-config-file').click();
}

async function handleImportConfig(event) {
    const file = event.target.files[0];
    if (!file) return;

    // Reset input so upload can be re-triggered for the same file
    event.target.value = '';

    const reader = new FileReader();
    reader.onload = async function(e) {
        const tomlText = e.target.result;
        try {
            const resp = await fetch('/api/config/import', {
                method: 'POST',
                headers: { 'Content-Type': 'text/plain' },
                body: tomlText
            });
            if (resp.ok) {
                const parsedConfig = await resp.json();
                loadConfig(parsedConfig);
                alert("Configuration imported successfully! Review the imported settings and click 'Apply Changes' to save them permanently.");
            } else {
                const err = await resp.text();
                alert(`Failed to parse configuration: ${err}`);
            }
        } catch (err) {
            alert(`Error importing configuration: ${err}`);
        }
    };
    reader.onerror = function() {
        alert("Error reading file.");
    };
    reader.readAsText(file);
}

async function testMqttConnection() {
    const btn = document.getElementById('btn-mqtt-test');
    const resultEl = document.getElementById('mqtt-test-result');
    
    const broker = document.getElementById('mqtt-broker').value.trim();
    if (!broker) {
        resultEl.innerText = "Error: Broker Hostname / IP is required.";
        resultEl.style.color = "var(--danger)";
        return;
    }
    
    const port = parseInt(document.getElementById('mqtt-port').value, 10) || 1883;
    const username = document.getElementById('mqtt-username').value.trim() || null;
    const password = document.getElementById('mqtt-password').value.trim() || null;
    if (password === '********') {
        resultEl.innerText = "Please re-enter the MQTT password to test the connection (redacted password cannot be verified).";
        resultEl.style.color = "var(--warning, #f59e0b)";
        return;
    }
    const baseTopic = document.getElementById('mqtt-base').value.trim() || "sensors";
    const haDiscovery = document.getElementById('mqtt-ha-discovery').checked;
    const haPrefix = document.getElementById('mqtt-ha-prefix').value.trim() || "homeassistant";
    
    // Disable button & show loading status
    btn.disabled = true;
    const originalText = btn.innerText;
    btn.innerText = "Testing...";
    
    resultEl.innerText = "Connecting & testing permissions...";
    resultEl.style.color = "var(--text-muted)";
    
    try {
        const payload = {
            "broker": broker,
            "port": port,
            "base-topic": baseTopic,
            "username": username,
            "password": password,
            "home-assistant-discovery": haDiscovery,
            "home-assistant-prefix": haPrefix
        };
        
        const response = await fetch('/api/mqtt/test', {
            method: 'POST',
            headers: {
                'Content-Type': 'application/json'
            },
            body: JSON.stringify(payload)
        });
        
        if (!response.ok) {
            const errText = await response.text();
            throw new Error(errText || `Server returned status ${response.status}`);
        }
        
        const data = await response.json();
        if (data.connected && !data.error) {
            resultEl.innerText = "Success: MQTT connection and all permissions verified!";
            resultEl.style.color = "var(--accent)";
        } else {
            resultEl.innerText = `Failed: ${data.error || "Unknown error"}`;
            resultEl.style.color = "var(--danger)";
        }
    } catch (e) {
        resultEl.innerText = `Connection test failed: ${e.message}`;
        resultEl.style.color = "var(--danger)";
    } finally {
        btn.disabled = false;
        btn.innerText = originalText;
    }
}

// Update age counters for mains and inverters
function updateAgeCounters() {
    const now = Math.floor(Date.now() / 1000);
    
    // Update mains/grid age
    const mainsUpdatedEl = document.getElementById('stat-mains-updated');
    if (mainsUpdatedEl) {
        const tsAttr = mainsUpdatedEl.getAttribute('data-timestamp');
        if (tsAttr) {
            const ts = parseInt(tsAttr, 10);
            const diff = now - ts;
            if (diff >= 0) {
                mainsUpdatedEl.innerText = `last updated: ${diff} second${diff === 1 ? '' : 's'} ago`;
            } else {
                mainsUpdatedEl.innerText = `last updated: just now`;
            }
        } else {
            mainsUpdatedEl.innerText = '';
        }
    }
    
    // Update inverter ages
    document.querySelectorAll('.inverter-age').forEach(el => {
        const tsAttr = el.getAttribute('data-timestamp');
        if (tsAttr) {
            const ts = parseInt(tsAttr, 10);
            const diff = now - ts;
            if (diff >= 0) {
                el.innerText = `last updated: ${diff} second${diff === 1 ? '' : 's'} ago`;
            } else {
                el.innerText = `last updated: just now`;
            }
        } else {
            el.innerText = '';
        }
    });
}

let lastSimulationData = null;
let simChartInstance = null;
let simDetailChartInstance = null;
let currentScenarioKey = 'evolved_heuristic';
let lastHoveredDate = null;
let lockedSimCell = null;

const scenarioNames = {
    no_battery: "Scenario A (No Battery)",
    baseline: "Scenario B (Baseline Solar)",
    auto: "Scenario C (Auto)",
    smart_heuristic: "Scenario D (Smart Heuristic)",
    lookahead_mpc: "Scenario E (Look-Ahead MPC)",
    adaptive_peak: "Scenario F (Adaptive Peak Shaving)",
    mpc_arbitrage: "Scenario G (MPC Arbitrage)",
    evolved_heuristic: "Scenario H (Evolved Heuristic)"
};

const metricNames = {
    usage: "Daily Household Usage (kWh)",
    solar: "Daily Solar Generation (kWh)",
    import: "Daily Grid Import (kWh)",
    export: "Daily Grid Export (kWh)",
    cycles: "Daily Battery Cycles",
    cost: "Daily Energy Cost ($)",
    net_bill: "Daily Net Bill (Energy Cost) ($)",
    savings: "Daily Net Savings (vs No Battery) ($)"
};

function getMetricColor(metric) {
    const rootStyle = getComputedStyle(document.documentElement);
    let varName = '--primary';
    if (metric === 'savings' || metric === 'export') {
        varName = '--accent';
    } else if (metric === 'solar') {
        varName = '--warning';
    } else if (metric === 'import' || metric === 'cost' || metric === 'net_bill') {
        varName = '--danger';
    }
    return rootStyle.getPropertyValue(varName).trim() || '#5147e5';
}

function formatMetricValue(metric, val) {
    if (metric === 'cost' || metric === 'net_bill' || metric === 'savings') {
        const sign = val < 0 ? '-' : '';
        return `${sign}$${Math.abs(val).toFixed(2)}`;
    }
    if (metric === 'cycles') {
        return val.toFixed(2);
    }
    return `${val.toFixed(1)} kWh`;
}

function getDailyDataset(scenarioKey, metric, data) {
    const dates = Object.keys(data.daily_solar || {}).sort();
    const values = dates.map(date => {
        if (metric === 'usage') {
            return data.daily_usage[date] || 0.0;
        } else if (metric === 'solar') {
            return data.daily_solar[date] || 0.0;
        } else {
            const mData = data[scenarioKey];
            if (!mData || !mData.daily || !mData.daily[date]) return 0.0;
            const d = mData.daily[date];
            if (metric === 'import') return d.import_kwh;
            if (metric === 'export') return d.export_kwh;
            if (metric === 'cycles') return d.cycles;
            if (metric === 'cost') return d.energy_cost;
            if (metric === 'net_bill') return d.energy_cost;
            if (metric === 'savings') {
                const noBatData = data.no_battery;
                if (noBatData && noBatData.daily && noBatData.daily[date]) {
                    return noBatData.daily[date].energy_cost - d.energy_cost;
                }
                return 0.0;
            }
            return 0.0;
        }
    });
    return { dates, values };
}

function showSimulationChart(scenarioKey, metric) {
    if (!lastSimulationData) return;
    
    currentScenarioKey = scenarioKey;
    
    const chartEl = document.getElementById('sim-chart');
    if (!chartEl) return;
    
    const { dates, values } = getDailyDataset(scenarioKey, metric, lastSimulationData);
    
    if (!lastHoveredDate && dates.length > 0) {
        lastHoveredDate = dates[dates.length - 1];
    }
    if (lastHoveredDate) {
        updateSimDetailChart(lastHoveredDate);
    }
    
    // Highlight matching cells and remove highlight from others
    document.querySelectorAll('.sim-metric-cell').forEach(cell => {
        const cScenario = cell.getAttribute('data-scenario');
        const cMetric = cell.getAttribute('data-metric');
        
        cell.classList.remove('active-chart');
        cell.classList.remove('locked-chart');
        
        if (lockedSimCell === cell) {
            cell.classList.add('locked-chart');
        } else if (cScenario === scenarioKey && cMetric === metric) {
            if (!lockedSimCell) {
                cell.classList.add('active-chart');
            }
        }
    });

    const metricName = metricNames[metric] || metric;
    const scenarioName = scenarioNames[scenarioKey] || scenarioKey;
    
    const datasetNameEl = document.getElementById('sim-chart-dataset-name');
    if (datasetNameEl) {
        datasetNameEl.innerText = `${scenarioName} - ${metricName}`;
    }
    
    const baseColor = getMetricColor(metric);
    const hslaColor = baseColor.replace('hsl', 'hsla').replace(')', ', 0.25)');
    const hslaTransparent = baseColor.replace('hsl', 'hsla').replace(')', ', 0.0)');
    
    const ctx = chartEl.getContext('2d');
    
    if (simChartInstance) {
        simChartInstance.destroy();
    }
    
    // Create gradient fill
    const gradient = ctx.createLinearGradient(0, 0, 0, 300);
    gradient.addColorStop(0, hslaColor);
    gradient.addColorStop(1, hslaTransparent);
    
    const textColor = '#8e95bf'; // --text-muted
    const gridColor = 'rgba(255, 255, 255, 0.05)';
    
    simChartInstance = new Chart(ctx, {
        type: 'line',
        data: {
            labels: dates,
            datasets: [{
                label: metricName,
                data: values,
                borderColor: baseColor,
                borderWidth: 2,
                backgroundColor: gradient,
                fill: true,
                tension: 0.3,
                pointRadius: dates.length > 60 ? 0 : 2,
                pointHoverRadius: 5,
                pointBackgroundColor: baseColor,
                pointBorderColor: '#fff',
                pointBorderWidth: 1,
            }]
        },
        options: {
            onHover: (event, activeElements) => {
                if (activeElements && activeElements.length > 0) {
                    const idx = activeElements[0].index;
                    const dateStr = dates[idx];
                    if (dateStr && dateStr !== lastHoveredDate) {
                        lastHoveredDate = dateStr;
                        updateSimDetailChart(dateStr);
                    }
                }
            },
            responsive: true,
            maintainAspectRatio: false,
            plugins: {
                legend: {
                    display: false
                },
                tooltip: {
                    mode: 'index',
                    intersect: false,
                    backgroundColor: 'rgba(22, 26, 49, 0.95)',
                    titleColor: '#fff',
                    titleFont: {
                        family: 'Outfit',
                        size: 13,
                        weight: '600'
                    },
                    bodyColor: '#f0f2fd',
                    bodyFont: {
                        family: 'Outfit',
                        size: 12
                    },
                    borderColor: 'rgba(255, 255, 255, 0.1)',
                    borderWidth: 1,
                    padding: 10,
                    cornerRadius: 8,
                    callbacks: {
                        label: function(context) {
                            let label = context.dataset.label || '';
                            if (label) {
                                label += ': ';
                            }
                            if (context.parsed.y !== null) {
                                label += formatMetricValue(metric, context.parsed.y);
                            }
                            return label;
                        }
                    }
                }
            },
            scales: {
                x: {
                    grid: {
                        color: gridColor,
                        borderColor: gridColor
                    },
                    ticks: {
                        color: textColor,
                        font: {
                            family: 'Outfit',
                            size: 10
                        },
                        maxRotation: 45,
                        minRotation: 45
                    }
                },
                y: {
                    grid: {
                        color: gridColor,
                        borderColor: gridColor
                    },
                    ticks: {
                        color: textColor,
                        font: {
                            family: 'Outfit',
                            size: 10
                        },
                        callback: function(value) {
                            return formatMetricValue(metric, value);
                        }
                    }
                }
            }
        }
    });
}

function updateSimDetailChart(dateStr) {
    if (!lastSimulationData || !dateStr) return;

    const detailCanvas = document.getElementById('sim-detail-chart');
    if (!detailCanvas) return;

    const indices = [];
    const allDates = lastSimulationData.dates;
    for (let i = 0; i < allDates.length; i++) {
        if (allDates[i] === dateStr) {
            indices.push(i);
        }
    }

    if (indices.length === 0) {
        console.warn("No high-resolution data found for date: " + dateStr);
        return;
    }

    const labels = indices.map(idx => lastSimulationData.time_labels[idx]);
    const solar = indices.map(idx => lastSimulationData.solar_history[idx]);
    const load = indices.map(idx => lastSimulationData.load_history[idx]);
    
    const scenarioData = lastSimulationData[currentScenarioKey];
    if (!scenarioData || !scenarioData.grid_history || !scenarioData.soc_history) {
        console.warn("No scenario data found for: " + currentScenarioKey);
        return;
    }

    const grid = indices.map(idx => scenarioData.grid_history[idx]);
    const soc = indices.map(idx => scenarioData.soc_history[idx]);

    const battery = [];
    for (let i = 0; i < indices.length; i++) {
        battery.push(load[i] - solar[i] - grid[i]);
    }

    const titleEl = document.getElementById('sim-detail-chart-title');
    if (titleEl) {
        const scenarioName = scenarioNames[currentScenarioKey] || currentScenarioKey;
        titleEl.innerText = `${dateStr} (${scenarioName})`;
    }

    const ctx = detailCanvas.getContext('2d');
    if (simDetailChartInstance) {
        simDetailChartInstance.destroy();
    }

    const textColor = '#8e95bf';
    const gridColor = 'rgba(255, 255, 255, 0.05)';

    simDetailChartInstance = new Chart(ctx, {
        type: 'line',
        data: {
            labels: labels,
            datasets: [
                {
                    label: 'Solar Power (W)',
                    data: solar,
                    borderColor: 'hsl(45, 100%, 50%)',
                    borderWidth: 2,
                    pointRadius: 0,
                    pointHoverRadius: 4,
                    fill: false,
                    tension: 0.3,
                    yAxisID: 'y'
                },
                {
                    label: 'Home Load (W)',
                    data: load,
                    borderColor: 'hsl(350, 100%, 60%)',
                    borderWidth: 2,
                    pointRadius: 0,
                    pointHoverRadius: 4,
                    fill: false,
                    tension: 0.3,
                    yAxisID: 'y'
                },
                {
                    label: 'Net Grid Power (W)',
                    data: grid,
                    borderColor: 'hsl(200, 100%, 50%)',
                    borderWidth: 2,
                    pointRadius: 0,
                    pointHoverRadius: 4,
                    fill: false,
                    tension: 0.3,
                    yAxisID: 'y'
                },
                {
                    label: 'Battery Power (W)',
                    data: battery,
                    borderColor: 'hsl(280, 80%, 65%)',
                    borderWidth: 2,
                    pointRadius: 0,
                    pointHoverRadius: 4,
                    fill: false,
                    tension: 0.3,
                    yAxisID: 'y'
                },
                {
                    label: 'Battery SoC (%)',
                    data: soc,
                    borderColor: 'hsl(145, 100%, 45%)',
                    borderWidth: 2,
                    backgroundColor: 'rgba(16, 185, 129, 0.05)',
                    pointRadius: 0,
                    pointHoverRadius: 4,
                    fill: true,
                    tension: 0.3,
                    yAxisID: 'y1'
                }
            ]
        },
        options: {
            responsive: true,
            maintainAspectRatio: false,
            interaction: {
                mode: 'index',
                intersect: false
            },
            plugins: {
                legend: {
                    display: true,
                    position: 'top',
                    labels: {
                        color: textColor,
                        font: { family: 'Outfit', size: 11 }
                    }
                },
                tooltip: {
                    backgroundColor: 'rgba(22, 26, 49, 0.95)',
                    titleColor: '#fff',
                    titleFont: { family: 'Outfit', size: 13, weight: '600' },
                    bodyColor: '#f0f2fd',
                    bodyFont: { family: 'Outfit', size: 12 },
                    borderColor: 'rgba(255, 255, 255, 0.1)',
                    borderWidth: 1,
                    padding: 10,
                    cornerRadius: 8,
                    callbacks: {
                        label: function(context) {
                            let label = context.dataset.label || '';
                            if (label) {
                                label += ': ';
                            }
                            if (context.parsed.y !== null) {
                                if (context.dataset.yAxisID === 'y1') {
                                    label += context.parsed.y.toFixed(1) + '%';
                                } else {
                                    label += context.parsed.y.toFixed(0) + ' W';
                                }
                            }
                            return label;
                        }
                    }
                }
            },
            scales: {
                x: {
                    grid: { color: gridColor, borderColor: gridColor },
                    ticks: {
                        color: textColor,
                        font: { family: 'Outfit', size: 10 },
                        maxTicksLimit: 24
                    }
                },
                y: {
                    position: 'left',
                    grid: { color: gridColor, borderColor: gridColor },
                    title: {
                        display: true,
                        text: 'Power (Watts)',
                        color: textColor,
                        font: { family: 'Outfit', size: 11 }
                    },
                    ticks: {
                        color: textColor,
                        font: { family: 'Outfit', size: 10 }
                    }
                },
                y1: {
                    position: 'right',
                    grid: { drawOnChartArea: false },
                    title: {
                        display: true,
                        text: 'State of Charge (%)',
                        color: textColor,
                        font: { family: 'Outfit', size: 11 }
                    },
                    min: 0,
                    max: 100,
                    ticks: {
                        color: textColor,
                        font: { family: 'Outfit', size: 10 }
                    }
                }
            }
        }
    });
}

async function runHistoricalSimulation() {
    lockedSimCell = null;
    const range = document.getElementById('sim-range').value;
    const btn = document.getElementById('btn-run-simulation');
    const loadingDiv = document.getElementById('sim-loading');
    const progressBar = document.getElementById('sim-progress-bar');
    const etaText = document.getElementById('sim-eta');
    const loadingText = document.getElementById('sim-loading-text');
    const resultsDiv = document.getElementById('sim-results');
    const badge = document.getElementById('sim-period-badge');
    const tableBody = document.getElementById('sim-table-body');

    btn.disabled = true;
    loadingDiv.style.display = 'block';
    resultsDiv.style.display = 'none';
    progressBar.style.width = '0%';
    etaText.innerText = 'ETA: Estimating...';
    loadingText.innerText = 'Initializing simulation...';

    const eventSource = new EventSource(`/api/simulation/run?range=${range}`);

    eventSource.onmessage = (event) => {
        try {
            const msg = JSON.parse(event.data);
            if (msg.type === 'Progress') {
                const pct = msg.percent;
                progressBar.style.width = `${pct.toFixed(0)}%`;
                loadingText.innerText = `Simulating battery control models... (${pct.toFixed(0)}%)`;
                if (msg.eta_seconds > 0) {
                    const sec = Math.ceil(msg.eta_seconds);
                    if (sec >= 60) {
                        const mins = Math.floor(sec / 60);
                        const secs = sec % 60;
                        etaText.innerText = `ETA: ~${mins}m ${secs}s remaining`;
                    } else {
                        etaText.innerText = `ETA: ~${sec}s remaining`;
                    }
                } else {
                    etaText.innerText = 'ETA: Estimating...';
                }
            } else if (msg.type === 'Result') {
                eventSource.close();
                btn.disabled = false;
                loadingDiv.style.display = 'none';

                const data = msg.response;
                badge.innerText = `${data.start_date.substring(0, 10)} to ${data.end_date.substring(0, 10)} (${data.records_simulated.toLocaleString()} records)`;

                const fmtVal = (val) => {
                    const sign = val < 0 ? '-' : '';
                    return `${sign}$${Math.abs(val).toFixed(2)}`;
                };

                const fmtSavings = (val, isBaseline = false) => {
                    if (isBaseline) return '-';
                    const style = val >= 0 ? 'color: var(--accent); font-weight: 600;' : 'color: var(--danger); font-weight: 600;';
                    const sign = val < 0 ? '-' : '';
                    return `<span style="${style}">${sign}$${Math.abs(val).toFixed(2)}</span>`;
                };

                const models = [
                    { name: "Scenario A: No Battery", key: "no_battery", isBaseline: true },
                    { name: "Scenario B: Baseline (Solar Self-Consumption)", key: "baseline" },
                    { name: "Scenario C: Auto (Period-Aware Regulation)", key: "auto" },
                    { name: "Scenario D: Smart Heuristic", key: "smart_heuristic" },
                    { name: "Scenario E: Look-Ahead MPC", key: "lookahead_mpc" },
                    { name: "Scenario F: Adaptive Peak Shaving", key: "adaptive_peak" },
                    { name: "Scenario G: MPC Arbitrage", key: "mpc_arbitrage" },
                    { name: "Scenario H: Evolved Heuristic", key: "evolved_heuristic" }
                ];

                const noBatteryBill = data.no_battery.net_bill;

                tableBody.innerHTML = models.map(m => {
                    const mData = data[m.key];
                    const netSavings = noBatteryBill - mData.net_bill;
                    
                    return `
                        <tr style="border-bottom: 1px solid var(--border-color);">
                            <td style="padding: 12px 15px; font-weight: 500; color: #fff;">${m.name}</td>
                            <td class="sim-metric-cell" data-scenario="${m.key}" data-metric="usage" style="padding: 12px 15px; text-align: right;">${data.total_usage_kwh.toFixed(1)}</td>
                            <td class="sim-metric-cell" data-scenario="${m.key}" data-metric="solar" style="padding: 12px 15px; text-align: right;">${data.total_solar_kwh.toFixed(1)}</td>
                            <td class="sim-metric-cell" data-scenario="${m.key}" data-metric="import" style="padding: 12px 15px; text-align: right;">${mData.import_kwh.toFixed(1)}</td>
                            <td class="sim-metric-cell" data-scenario="${m.key}" data-metric="export" style="padding: 12px 15px; text-align: right;">${mData.export_kwh.toFixed(1)}</td>
                            <td class="${m.isBaseline ? '' : 'sim-metric-cell'}" data-scenario="${m.key}" data-metric="cycles" style="padding: 12px 15px; text-align: right;">${m.isBaseline ? '-' : mData.cycles.toFixed(1)}</td>
                            <td class="sim-metric-cell" data-scenario="${m.key}" data-metric="cost" style="padding: 12px 15px; text-align: right;">${fmtVal(mData.energy_cost)}</td>
                            <td style="padding: 12px 15px; text-align: right;">${fmtVal(mData.demand_charges)}</td>
                            <td class="sim-metric-cell" data-scenario="${m.key}" data-metric="net_bill" style="padding: 12px 15px; text-align: right; font-weight: 600; color: var(--primary);">${fmtVal(mData.net_bill)}</td>
                            <td class="${m.isBaseline ? '' : 'sim-metric-cell'}" data-scenario="${m.key}" data-metric="savings" style="padding: 12px 15px; text-align: right;">${fmtSavings(netSavings, m.isBaseline)}</td>
                        </tr>
                    `;
                }).join('');

                const insightsDiv = document.getElementById('sim-insights');
                const suggestChargeVal = document.getElementById('suggest-charge-val');
                const suggestDischargeVal = document.getElementById('suggest-discharge-val');

                if (data.suggest_charge_threshold !== undefined && data.suggest_charge_threshold !== null &&
                    data.suggest_discharge_threshold !== undefined && data.suggest_discharge_threshold !== null) {
                    suggestChargeVal.innerText = data.suggest_charge_threshold.toFixed(1);
                    suggestDischargeVal.innerText = data.suggest_discharge_threshold.toFixed(1);
                    insightsDiv.style.display = 'block';
                } else {
                    insightsDiv.style.display = 'none';
                }

                // Save dynamic reference for hover events
                lastSimulationData = data;

                // Attach hover and click listeners to all metric cells
                document.querySelectorAll('.sim-metric-cell').forEach(cell => {
                    cell.addEventListener('mouseenter', () => {
                        if (lockedSimCell) return;
                        const scenario = cell.getAttribute('data-scenario');
                        const metric = cell.getAttribute('data-metric');
                        showSimulationChart(scenario, metric);
                    });

                    cell.addEventListener('click', () => {
                        const scenario = cell.getAttribute('data-scenario');
                        const metric = cell.getAttribute('data-metric');
                        if (lockedSimCell === cell) {
                            lockedSimCell = null;
                        } else {
                            lockedSimCell = cell;
                        }
                        showSimulationChart(scenario, metric);
                    });
                });

                // Display default chart (Scenario H, Net Savings)
                showSimulationChart("evolved_heuristic", "savings");

                resultsDiv.style.display = 'block';
            } else if (msg.type === 'Error') {
                eventSource.close();
                btn.disabled = false;
                loadingDiv.style.display = 'none';
                alert("Failed to run historical simulation: " + msg.message);
            }
        } catch (e) {
            console.error("Failed to parse SSE data", e);
        }
    };

    eventSource.onerror = (err) => {
        eventSource.close();
        btn.disabled = false;
        loadingDiv.style.display = 'none';
        alert("Failed to run historical simulation: Connection closed unexpectedly.");
        console.error("SSE error", err);
    };
}

// Initialize UI
window.addEventListener('load', () => {
    loadConfig();
    fetchStatus();
    checkTuningStatus();
    setInterval(fetchStatus, 3000); // Poll status every 3s
    setInterval(updateAgeCounters, 1000); // Update elapsed age counters every 1s
});

// Model Tuning UI State
let tuningEventSource = null;
let currentEvolvedParams = null;
let selectedResultsMonth = null;

async function checkTuningStatus() {
    try {
        const res = await fetch('/api/train/status');
        if (!res.ok) return;
        const progress = await res.json();
        
        if (progress.logs && progress.logs.length > 0) {
            const consoleEl = document.getElementById('tune-console');
            const consoleCard = document.getElementById('tune-console-card');
            if (consoleEl && consoleCard) {
                consoleCard.style.display = 'block';
                consoleEl.innerText = progress.logs.join('\n');
                consoleEl.scrollTop = consoleEl.scrollHeight;
            }
        }

        if (progress.is_running) {
            // Training is currently active! Reconnect to stream.
            document.getElementById('btn-start-tuning').disabled = true;
            document.getElementById('btn-cancel-tuning').disabled = false;
            document.getElementById('tune-progress-card').style.display = 'block';
            
            // Set initial stats
            if (progress.total_generations > 0) {
                document.getElementById('tune-stat-gen').innerText = `${progress.last_generation} / ${progress.total_generations}`;
            }
            if (progress.best_cost > 0) {
                document.getElementById('tune-stat-cost').innerText = `$${progress.best_cost.toFixed(2)}`;
            }
            if (progress.bill > 0 || progress.cycles > 0) {
                document.getElementById('tune-stat-bill').innerText = `$${progress.bill.toFixed(2)} / ${progress.cycles.toFixed(1)} cycles`;
            }
            if (progress.percent > 0) {
                document.getElementById('tune-progress-bar').style.width = `${progress.percent}%`;
                document.getElementById('tune-progress-title').innerText = `Training Status: In Progress (${progress.percent.toFixed(0)}%)`;
            }
            
            initTuningProgressStream();
        } else if (progress.best_params_monthly) {
            // Completed previously, show results comparison
            currentEvolvedParams = progress.best_params_monthly;
            renderTunedParametersComparison();
        } else if (progress.best_params) {
            currentEvolvedParams = progress.best_params;
            renderTunedParametersComparison();
        }
    } catch (e) {
        console.error("Error checking training status:", e);
    }
}

function appendTuneLog(line) {
    const consoleEl = document.getElementById('tune-console');
    if (consoleEl) {
        if (consoleEl.innerText === "Console ready...") {
            consoleEl.innerText = "";
        }
        consoleEl.innerText += line + "\n";
        consoleEl.scrollTop = consoleEl.scrollHeight;
    }
}

async function startTuning() {
    const seed = document.getElementById('tune-seed').checked;
    const generations = parseInt(document.getElementById('tune-generations').value) || 300;
    const populationSize = parseInt(document.getElementById('tune-popsize').value) || 40;
    const cyclePenalty = parseFloat(document.getElementById('tune-penalty').value) || 35.0;
    const coresVal = document.getElementById('tune-cores').value;
    const cores = coresVal === 'auto' ? null : parseInt(coresVal);

    const btnStart = document.getElementById('btn-start-tuning');
    const btnCancel = document.getElementById('btn-cancel-tuning');
    const progressCard = document.getElementById('tune-progress-card');
    const consoleCard = document.getElementById('tune-console-card');
    const resultsCard = document.getElementById('tune-results-card');
    const consoleEl = document.getElementById('tune-console');

    // UI transitions
    btnStart.disabled = true;
    btnCancel.disabled = false;
    progressCard.style.display = 'block';
    consoleCard.style.display = 'block';
    resultsCard.style.display = 'none';
    
    document.getElementById('tune-progress-bar').style.width = '0%';
    document.getElementById('tune-progress-title').innerText = "Training Status: Starting...";
    document.getElementById('tune-stat-gen').innerText = `-- / ${generations}`;
    document.getElementById('tune-stat-cost').innerText = "--";
    document.getElementById('tune-stat-bill').innerText = "--";
    consoleEl.innerText = "Initializing native Rust Genetic Algorithm optimizer...\n";

    try {
        const res = await fetch('/api/train/start', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({
                seed: seed,
                generations: generations,
                population_size: populationSize,
                cycle_penalty: cyclePenalty,
                cores: cores
            })
        });

        if (!res.ok) {
            const err = await res.text();
            throw new Error(err || `Status code ${res.status}`);
        }

        appendTuneLog("Native optimizer successfully started. Connecting to live progress stream...");
        initTuningProgressStream();
    } catch (e) {
        btnStart.disabled = false;
        btnCancel.disabled = true;
        appendTuneLog(`Error starting training: ${e.message}`);
        document.getElementById('tune-progress-title').innerText = "Training Status: Failed to Start";
    }
}

function initTuningProgressStream() {
    if (tuningEventSource) {
        tuningEventSource.close();
    }

    tuningEventSource = new EventSource('/api/train/progress');
    
    tuningEventSource.onmessage = (event) => {
        try {
            const msg = JSON.parse(event.data);
            
            // Append log line
            if (msg.log_line) {
                appendTuneLog(msg.log_line);
            }

            // Update metrics
            if (msg.total_gens > 0) {
                document.getElementById('tune-stat-gen').innerText = `${msg.gen_num} / ${msg.total_gens}`;
            }
            if (msg.best_cost > 0) {
                document.getElementById('tune-stat-cost').innerText = `$${msg.best_cost.toFixed(2)}`;
            }
            if (msg.bill > 0 || msg.cycles > 0) {
                document.getElementById('tune-stat-bill').innerText = `$${msg.bill.toFixed(2)} / ${msg.cycles.toFixed(1)} cycles`;
            }
            
            if (msg.percent > 0) {
                document.getElementById('tune-progress-bar').style.width = `${msg.percent}%`;
                document.getElementById('tune-progress-title').innerText = `Training Status: In Progress (${msg.percent.toFixed(0)}%)`;
            }

            if (msg.best_params_monthly) {
                currentEvolvedParams = msg.best_params_monthly;
            } else if (msg.best_params) {
                currentEvolvedParams = msg.best_params;
            }

            if (msg.done) {
                tuningEventSource.close();
                tuningEventSource = null;
                
                document.getElementById('btn-start-tuning').disabled = false;
                document.getElementById('btn-cancel-tuning').disabled = true;

                if (msg.error) {
                    document.getElementById('tune-progress-title').innerText = "Training Status: Interrupted / Error";
                    appendTuneLog(`\n[Tuning failed]: ${msg.error}`);
                } else {
                    document.getElementById('tune-progress-bar').style.width = '100%';
                    document.getElementById('tune-progress-title').innerText = "Training Status: Successfully Completed";
                    appendTuneLog(`\n[Tuning complete] Optimized parameters retrieved successfully.`);
                    renderTunedParametersComparison();
                }
            }
        } catch (e) {
            console.error("Failed to parse training progress data", e);
        }
    };

    tuningEventSource.onerror = (err) => {
        console.error("SSE training stream error", err);
        appendTuneLog("[Warning] Connection to training stream lost. Reconnecting...");
    };
}

async function cancelTuning() {
    try {
        appendTuneLog("\nSending cancellation request...");
        const res = await fetch('/api/train/cancel', { method: 'POST' });
        if (!res.ok) {
            const err = await res.text();
            throw new Error(err);
        }
        appendTuneLog("Cancellation request acknowledged.");
    } catch (e) {
        appendTuneLog(`Error cancelling training: ${e.message}`);
    }
}

function renderTunedParametersComparison() {
    if (!currentEvolvedParams) return;

    const selectEl = document.getElementById('tune-results-month-select');
    const containerEl = document.getElementById('tune-month-select-container');

    let isMonthly = true;
    if (currentEvolvedParams.neg_price_threshold !== undefined || currentEvolvedParams["neg-price-threshold"] !== undefined) {
        isMonthly = false;
    }

    let evolvedParamsForMonth = currentEvolvedParams;
    let currentControl = currentConfig["Solax-BatteryControl"] || currentConfig.battery_control || {};
    let currentEvolved = currentControl["evolved-heuristic"] || currentControl.evolved_heuristic || {};

    if (isMonthly) {
        containerEl.style.display = 'flex';
        const months = Object.keys(currentEvolvedParams).sort((a, b) => parseInt(a) - parseInt(b));
        
        if (months.length === 0) return;

        if (!selectedResultsMonth || !currentEvolvedParams[selectedResultsMonth]) {
            selectedResultsMonth = months[0];
        }

        const monthNames = {
            "1": "January", "2": "February", "3": "March", "4": "April",
            "5": "May", "6": "June", "7": "July", "8": "August",
            "9": "September", "10": "October", "11": "November", "12": "December"
        };

        selectEl.innerHTML = months.map(m => `
            <option value="${m}" ${m === selectedResultsMonth ? "selected" : ""}>${monthNames[m] || 'Month ' + m}</option>
        `).join('');

        const currentMonthlyMap = currentControl["evolved-heuristic-monthly"] || currentControl.evolved_heuristic_monthly || {};
        currentEvolved = currentMonthlyMap[selectedResultsMonth] || currentControl["evolved-heuristic"] || currentControl.evolved_heuristic || {};
        evolvedParamsForMonth = currentEvolvedParams[selectedResultsMonth] || {};
    } else {
        containerEl.style.display = 'none';
    }

    const body = document.getElementById('tune-results-body');

    const paramMeta = [
        { key: "neg_price_threshold", label: "Negative Price Threshold", desc: "Cents/kWh threshold below which battery charges from grid at full rate.", unit: "¢" },
        { key: "export_dump_threshold", label: "Export Dump Threshold", desc: "Cents/kWh threshold above which battery discharges at max power to export.", unit: "¢" },
        { key: "tier2_export_dump_threshold", label: "Tier 2 Export Dump Threshold", desc: "Cents/kWh threshold above which battery discharges to tier-2 reserve.", unit: "¢" },
        { key: "tier2_dump_reserve", label: "Tier 2 Dump Reserve", desc: "Minimum capacity (kWh) to reserve during tier-2 export periods.", unit: " kWh" },
        { key: "dump_reserve_demand", label: "Dump Reserve (Peak)", desc: "Minimum capacity (kWh) to reserve during peak demand window.", unit: " kWh" },
        { key: "dump_reserve_normal", label: "Dump Reserve (Normal)", desc: "Minimum capacity (kWh) to reserve during normal/cheap periods.", unit: " kWh" },
        { key: "pre_charge_price_threshold", label: "Pre-Charge Price Threshold", desc: "Charge from grid if import price is below this cents/kWh.", unit: "¢" },
        { key: "pre_charge_soc_limit", label: "Pre-Charge SOC Limit", desc: "Stop pre-charging once battery reaches this capacity ratio (scaled by forecast).", unit: "", format: v => `${(v * 100).toFixed(0)}%` },
        { key: "forecast_solar_weight", label: "Forecast Solar Weight", desc: "Factor scaling down pre-charge SOC target based on forecast daytime solar (kWh).", unit: "", format: v => `${v.toFixed(3)}` },
        { key: "pre_charge_start_hour", label: "Pre-Charge Start Hour", desc: "Hour of day (0-23) when pre-charging is permitted.", unit: ":00" },
        { key: "use_adaptive_shaving", label: "Use Adaptive Shaving", desc: "Enables dynamic monthly peak target calculation.", unit: "", format: v => v ? "Enabled" : "Disabled" },
        { key: "adaptive_safety_buffer", label: "Adaptive Safety Buffer", desc: "Safety threshold (W) added to peak limit to avoid demand spikes.", unit: " W" }
    ];

    body.innerHTML = paramMeta.map(p => {
        const keyKebab = p.key.replace(/_/g, '-');
        const curVal = currentEvolved[p.key] !== undefined ? currentEvolved[p.key] : 
                      (currentEvolved[keyKebab] !== undefined ? currentEvolved[keyKebab] : "-");
        const val = evolvedParamsForMonth[p.key] !== undefined ? evolvedParamsForMonth[p.key] : 
                   (evolvedParamsForMonth[keyKebab] !== undefined ? evolvedParamsForMonth[keyKebab] : "-");
        
        const fmt = (v) => {
            if (v === "-") return "-";
            if (p.format) return p.format(v);
            return typeof v === 'number' ? `${v.toFixed(1)}${p.unit}` : `${v}${p.unit}`;
        };

        return `
            <tr style="border-bottom: 1px solid var(--border-color);">
                <td style="padding: 12px 15px; font-weight: 500; color: #fff;">${p.label}</td>
                <td style="padding: 12px 15px;">${fmt(curVal)}</td>
                <td style="padding: 12px 15px; font-weight: 600; color: var(--accent);">${fmt(val)}</td>
                <td style="padding: 12px 15px; font-size: 0.85rem; color: var(--text-muted);">${p.desc}</td>
            </tr>
        `;
    }).join('');

    document.getElementById('btn-apply-tuning').disabled = false;
    document.getElementById('tune-apply-status').innerText = "";
    document.getElementById('tune-results-card').style.display = 'block';
}

function changeResultsMonth(month) {
    selectedResultsMonth = month;
    renderTunedParametersComparison();
}

async function applyTuning() {
    if (!currentEvolvedParams) return;

    const btn = document.getElementById('btn-apply-tuning');
    const statusText = document.getElementById('tune-apply-status');

    btn.disabled = true;
    statusText.innerText = "Applying evolved parameters...";

    try {
        const res = await fetch('/api/train/apply', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify(currentEvolvedParams)
        });

        if (!res.ok) {
            const err = await res.text();
            throw new Error(err);
        }

        statusText.innerText = "Parameters applied and daemon reloaded successfully!";
        statusText.style.color = "var(--accent)";
        
        // Refresh local config cache
        await loadConfig();
    } catch (e) {
        btn.disabled = false;
        statusText.innerText = `Failed to apply: ${e.message}`;
        statusText.style.color = "var(--danger)";
    }
}

async function exportConfigOnlyJSON() {
    try {
        const r = await fetch('/api/config');
        if (!r.ok) return alert("Failed to fetch configuration.");
        const cfg = await r.json();
        const dataStr = "data:text/json;charset=utf-8," + encodeURIComponent(JSON.stringify(cfg, null, 2));
        const dlAnchor = document.createElement('a');
        const nowStr = new Date().toISOString().replace(/[:.]/g, '-');
        dlAnchor.setAttribute("href", dataStr);
        dlAnchor.setAttribute("download", `powerscraper_config_${nowStr}.json`);
        document.body.appendChild(dlAnchor);
        dlAnchor.click();
        dlAnchor.remove();
    } catch (e) {
        alert("Error exporting config: " + e.message);
    }
}

async function restoreBackupFromFile() {
    const input = document.getElementById('restore-file-input');
    if (!input || !input.files || input.files.length === 0) {
        return alert("Please select a valid backup file (.json.xz or .json) first.");
    }
    const file = input.files[0];
    const reader = new FileReader();
    reader.onload = async function(e) {
        try {
            const resp = await fetch('/api/backup/import', {
                method: 'POST',
                headers: { 'Content-Type': 'application/octet-stream' },
                body: e.target.result
            });
            if (resp.ok) {
                const result = await resp.json();
                alert(`Backup restored successfully! (${result.imported_telemetry_records || 0} telemetry history records imported)`);
                location.reload();
            } else {
                const errText = await resp.text();
                alert("Backup restore failed: " + errText);
            }
        } catch (err) {
            alert("Failed to upload backup file: " + err.message);
        }
    };
    reader.readAsArrayBuffer(file);
}

// --- History Tab Logic & 5 Stacked Metric Charts ---
let currentHistoryRange = '24h';
let customHistoryStart = null;
let customHistoryEnd = null;
let historyChartInstances = {
    solar: null,
    batterySoc: null,
    batteryPower: null,
    gridPower: null,
    houseUsage: null
};

function openHistorySettingsModal() {
    const modal = document.getElementById('history-settings-modal');
    if (modal) modal.style.display = 'flex';
}

function closeHistorySettingsModal() {
    const modal = document.getElementById('history-settings-modal');
    if (modal) modal.style.display = 'none';
}

async function saveHistorySettingsAndClose() {
    closeHistorySettingsModal();
    if (typeof saveConfiguration === 'function') {
        await saveConfiguration();
    }
}

function setHistoryRange(rangeKey, btnEl) {
    document.querySelectorAll('.history-range-btn').forEach(b => b.classList.remove('active'));
    if (btnEl) btnEl.classList.add('active');
    
    const customBox = document.getElementById('history-custom-range-box');
    if (customBox) customBox.style.display = 'none';
    currentHistoryRange = rangeKey;
    updateHistoryUrlHash();
    fetchAndRenderHistoryCharts();
}

function toggleCustomHistoryRange(btnEl) {
    document.querySelectorAll('.history-range-btn').forEach(b => b.classList.remove('active'));
    if (btnEl) btnEl.classList.add('active');
    
    const customBox = document.getElementById('history-custom-range-box');
    if (customBox) customBox.style.display = customBox.style.display === 'none' ? 'flex' : 'none';
}

function applyCustomHistoryRange() {
    const startVal = document.getElementById('history-start-picker').value;
    const endVal = document.getElementById('history-end-picker').value;
    if (!startVal || !endVal) {
        return alert("Please select both start and end timestamps.");
    }
    customHistoryStart = Math.floor(new Date(startVal).getTime() / 1000);
    customHistoryEnd = Math.floor(new Date(endVal).getTime() / 1000);
    currentHistoryRange = 'custom';
    updateHistoryUrlHash();
    fetchAndRenderHistoryCharts();
}

async function fetchAndRenderHistoryCharts() {
    if ((!currentConfig || Object.keys(currentConfig).length === 0) && typeof loadConfig === 'function') {
        await loadConfig();
    }

    let now = Math.floor(Date.now() / 1000);
    let startTs = now - 86400;
    let endTs = now;

    if (currentHistoryRange === '1h') startTs = now - 3600;
    else if (currentHistoryRange === '6h') startTs = now - 21600;
    else if (currentHistoryRange === '12h') startTs = now - 43200;
    else if (currentHistoryRange === '24h') startTs = now - 86400;
    else if (currentHistoryRange === '7d') startTs = now - 7 * 86400;
    else if (currentHistoryRange === '30d') startTs = now - 30 * 86400;
    else if (currentHistoryRange === 'custom' && customHistoryStart && customHistoryEnd) {
        startTs = customHistoryStart;
        endTs = customHistoryEnd;
    }

    const startDateStr = new Date(startTs * 1000).toLocaleString();
    const endDateStr = new Date(endTs * 1000).toLocaleString();
    const infoEl = document.getElementById('history-timeline-info');
    if (infoEl) infoEl.textContent = `${startDateStr} — ${endDateStr}`;

    const chartIds = ['chart-history-solar', 'chart-history-battery-soc', 'chart-history-battery-power', 'chart-history-grid-power', 'chart-history-house-usage'];
    chartIds.forEach(id => {
        const el = document.getElementById(id);
        if (el) {
            const card = el.closest('.glass-card');
            if (card) card.classList.add('graph-loading-pulse');
            else el.classList.add('graph-loading-pulse');
        }
    });

    try {
        const t0 = performance.now();
        const maxPixels = Math.max(window.innerWidth || 1200, 800);
        const chartTopics = getChartTopicsToFetch(typeof currentConfig !== 'undefined' ? currentConfig : null);
        const topicsParam = chartTopics.map(t => encodeURIComponent(t)).join(',');
        const resp = await fetch(`/api/history?start=${startTs}&end=${endTs}&max_pixels=${maxPixels}&topics=${topicsParam}`);
        const t1 = performance.now();
        if (!resp.ok) {
            chartIds.forEach(id => {
                const el = document.getElementById(id);
                if (el) {
                    const card = el.closest('.glass-card');
                    if (card) card.classList.remove('graph-loading-pulse');
                    el.classList.remove('graph-loading-pulse');
                }
            });
            return;
        }
        const records = await resp.json();
        const t2 = performance.now();
        renderHistoryCharts(records, startTs, endTs);
        const t3 = performance.now();

        // Ensure minimum duration (250ms) so smooth pulse transition is visually perceptible
        const elapsed = t3 - t0;
        const minPulseMs = 250;
        if (elapsed < minPulseMs) {
            await new Promise(r => setTimeout(r, minPulseMs - elapsed));
        }

        chartIds.forEach(id => {
            const el = document.getElementById(id);
            if (el) {
                const card = el.closest('.glass-card');
                if (card) card.classList.remove('graph-loading-pulse');
                el.classList.remove('graph-loading-pulse');
            }
        });

        const serverTiming = resp.headers.get('Server-Timing') || 'N/A';
        console.log(`[Profile Graph Loading] Network Fetch: ${(t1 - t0).toFixed(1)}ms, JSON Parse: ${(t2 - t1).toFixed(1)}ms, Chart Render: ${(t3 - t2).toFixed(1)}ms, Total Frontend: ${(t3 - t0).toFixed(1)}ms, Decimated Points: ${records.length}, Server-Timing: [${serverTiming}]`);
    } catch (e) {
        console.error("Failed to fetch history telemetry:", e);
        chartIds.forEach(id => {
            const el = document.getElementById(id);
            if (el) {
                const card = el.closest('.glass-card');
                if (card) card.classList.remove('graph-loading-pulse');
                el.classList.remove('graph-loading-pulse');
            }
        });
    }
}

function renderHistoryCharts(records, startTs, endTs) {
    const rangeSecs = endTs - startTs;
    let bucketSize = 60; // 1 min default
    if (rangeSecs > 7 * 86400) bucketSize = 1800; // 30 min
    else if (rangeSecs > 24 * 3600) bucketSize = 300; // 5 min

    // Extract unique topics for Solar, Battery Capacity, and Battery Power
    const solarTopicsSet = new Set();
    const batterySocTopicsSet = new Set();
    const batteryPowerTopicsSet = new Set();

    for (const r of records) {
        const tLower = r.topic.toLowerCase();
        if ((tLower.includes('pv') || tLower.includes('solar')) && tLower.includes('power') && !tLower.includes('request')) {
            if (!isTopicDisabledByNoPv(r.topic, typeof currentConfig !== 'undefined' ? currentConfig : null)) {
                solarTopicsSet.add(r.topic);
            }
        } else if (tLower.includes('battery capacity') || tLower.includes('battery soc') || tLower.endsWith('soc')) {
            batterySocTopicsSet.add(r.topic);
        } else if (tLower.includes('battery power') && !tLower.includes('request')) {
            batteryPowerTopicsSet.add(r.topic);
        }
    }
    const solarTopics = Array.from(solarTopicsSet).sort();
    const batterySocTopics = Array.from(batterySocTopicsSet).sort();
    const batteryPowerTopics = Array.from(batteryPowerTopicsSet).sort();

    const configuredSource = (typeof currentConfig !== 'undefined' && currentConfig?.['Solax-BatteryControl']?.source)
        ? String(currentConfig['Solax-BatteryControl'].source).toLowerCase()
        : null;

    const bucketMap = new Map();
    for (let ts = Math.floor(startTs / bucketSize) * bucketSize; ts <= endTs; ts += bucketSize) {
        bucketMap.set(ts, {
            solarMap: new Map(),
            batterySocMap: new Map(),
            batteryPowerMap: new Map(),
            mainsGridPowerList: [],
            fallbackGridPowerList: [],
            houseUsageList: []
        });
    }

    for (const r of records) {
        const bTs = Math.floor(r.timestamp / bucketSize) * bucketSize;
        let entry = bucketMap.get(bTs);
        if (!entry) {
            entry = {
                solarMap: new Map(),
                batterySocMap: new Map(),
                batteryPowerMap: new Map(),
                mainsGridPowerList: [],
                fallbackGridPowerList: [],
                houseUsageList: []
            };
            bucketMap.set(bTs, entry);
        }

        const tLower = r.topic.toLowerCase();
        if ((tLower.includes('pv') || tLower.includes('solar')) && tLower.includes('power') && !tLower.includes('request')) {
            if (!isTopicDisabledByNoPv(r.topic, typeof currentConfig !== 'undefined' ? currentConfig : null)) {
                const currentList = entry.solarMap.get(r.topic) || [];
                currentList.push(r.value);
                entry.solarMap.set(r.topic, currentList);
            }
        } else if (tLower.includes('battery capacity') || tLower.includes('battery soc') || tLower.endsWith('soc')) {
            const currentList = entry.batterySocMap.get(r.topic) || [];
            currentList.push(r.value);
            entry.batterySocMap.set(r.topic, currentList);
        } else if (tLower.includes('battery power') && !tLower.includes('request')) {
            const currentList = entry.batteryPowerMap.get(r.topic) || [];
            currentList.push(r.value);
            entry.batteryPowerMap.set(r.topic, currentList);
        } else if (
            (configuredSource && (tLower === `${configuredSource}/total system power` || tLower === `${configuredSource}/total active power`)) ||
            (!configuredSource && (tLower.endsWith('/total active power') || tLower.endsWith('/total system power')))
        ) {
            entry.mainsGridPowerList.push(r.value);
        } else if (tLower.endsWith('/total active power') || tLower.endsWith('/total system power')) {
            entry.fallbackGridPowerList.push(r.value);
        } else if (r.topic === 'aggregate/Usage' || r.topic === 'sensors/aggregate/Usage' || tLower.endsWith('/usage')) {
            entry.houseUsageList.push(r.value);
        }
    }

    const sortedTimestamps = Array.from(bucketMap.keys()).sort((a, b) => a - b);
    const labels = sortedTimestamps.map(ts => {
        const d = new Date(ts * 1000);
        return rangeSecs > 24 * 3600
            ? `${d.getMonth()+1}/${d.getDate()} ${String(d.getHours()).padStart(2,'0')}:${String(d.getMinutes()).padStart(2,'0')}`
            : `${String(d.getHours()).padStart(2,'0')}:${String(d.getMinutes()).padStart(2,'0')}`;
    });

    const gridPowerData = [];
    const houseUsageData = [];

    for (const ts of sortedTimestamps) {
        const b = bucketMap.get(ts);

        let solarKw = 0;
        for (const list of b.solarMap.values()) {
            if (list.length > 0) {
                solarKw += (list.reduce((acc, v) => acc + v, 0) / list.length) / 1000.0;
            }
        }

        let batteryKw = 0;
        for (const list of b.batteryPowerMap.values()) {
            if (list.length > 0) {
                batteryKw += (list.reduce((acc, v) => acc + v, 0) / list.length) / 1000.0;
            }
        }

        let gridKw = 0;
        const activeGridList = b.mainsGridPowerList.length > 0 ? b.mainsGridPowerList : b.fallbackGridPowerList;
        if (activeGridList.length > 0) {
            gridKw = (activeGridList.reduce((acc, v) => acc + v, 0) / activeGridList.length) / 1000.0;
        }

        let usageKw = 0;
        if (b.houseUsageList.length > 0) {
            usageKw = (b.houseUsageList.reduce((acc, v) => acc + v, 0) / b.houseUsageList.length) / 1000.0;
        } else {
            // Fallback calculation: Household Usage = Solar + Battery Discharging + Grid Import
            usageKw = Math.max(0, solarKw + batteryKw + gridKw);
        }

        gridPowerData.push(parseFloat(gridKw.toFixed(2)));
        houseUsageData.push(parseFloat(usageKw.toFixed(2)));
    }

    const textColor = '#8e95bf';
    const gridColor = 'rgba(255, 255, 255, 0.05)';

    // Build Solar Datasets (stacked per PV topic)
    const hslHues = [45, 25, 65, 15, 80, 5, 55, 35];
    const solarDatasets = [];
    if (solarTopics.length > 0) {
        solarTopics.forEach((topic, idx) => {
            const hue = hslHues[idx % hslHues.length];
            const data = sortedTimestamps.map(ts => {
                const b = bucketMap.get(ts);
                const list = b.solarMap.get(topic) || [];
                return list.length > 0 ? parseFloat((list.reduce((acc, v) => acc + v, 0) / list.length / 1000.0).toFixed(2)) : 0;
            });
            let displayLabel = topic.replace('/Power', '').replace(' Power', '');
            solarDatasets.push({
                label: displayLabel,
                data: data,
                borderColor: `hsl(${hue}, 100%, 50%)`,
                backgroundColor: `hsla(${hue}, 100%, 50%, 0.35)`,
                borderWidth: 1.5,
                pointRadius: 0,
                pointHoverRadius: 4,
                tension: 0.3,
                fill: 'origin',
                spanGaps: true,
                stack: 'solar_stack'
            });
        });
    } else {
        const data = sortedTimestamps.map(ts => {
            const b = bucketMap.get(ts);
            let totalSum = 0;
            for (const list of b.solarMap.values()) {
                if (list.length > 0) {
                    totalSum += list.reduce((acc, v) => acc + v, 0) / list.length;
                }
            }
            return parseFloat((totalSum / 1000.0).toFixed(2));
        });
        solarDatasets.push({
            label: 'Solar Generation (kW)',
            data: data,
            borderColor: 'hsl(45, 100%, 50%)',
            backgroundColor: 'rgba(245, 158, 11, 0.1)',
            borderWidth: 2,
            pointRadius: 0,
            pointHoverRadius: 4,
            tension: 0.3,
            fill: true,
            spanGaps: true
        });
    }

    // Build Battery Capacity Datasets (stacked per battery topic in kWh)
    const batterySocDatasets = [];
    const socHues = [145, 175, 120, 195, 100];
    if (batterySocTopics.length > 0) {
        batterySocTopics.forEach((topic, idx) => {
            const hue = socHues[idx % socHues.length];
            const invName = getInverterFromTopicOrName(topic, typeof currentConfig !== 'undefined' ? currentConfig : null);
            const capKwh = getInverterCapacityKwh(invName, typeof currentConfig !== 'undefined' ? currentConfig : null);

            let lastVal = null;
            const data = sortedTimestamps.map(ts => {
                const b = bucketMap.get(ts);
                const list = b.batterySocMap.get(topic) || [];
                if (list.length === 0) return lastVal;
                const avgSoc = list.reduce((acc, v) => acc + v, 0) / list.length;
                let val;
                if (capKwh !== null && capKwh > 0) {
                    val = parseFloat((capKwh * (avgSoc / 100.0)).toFixed(2));
                } else {
                    val = parseFloat((avgSoc / 10.0).toFixed(2)); // fallback if capacity unknown
                }
                lastVal = val;
                return val;
            });
            let displayLabel = topic.replace('/Battery Capacity', '').replace('/Battery SOC', '').replace('/SOC', '').replace(' Capacity', '');
            if (capKwh !== null && capKwh > 0) {
                displayLabel += ` (${capKwh.toFixed(1)} kWh max)`;
            }
            batterySocDatasets.push({
                label: displayLabel,
                data: data,
                borderColor: `hsl(${hue}, 100%, 45%)`,
                backgroundColor: `hsla(${hue}, 100%, 45%, 0.3)`,
                borderWidth: 1.5,
                pointRadius: 0,
                pointHoverRadius: 4,
                tension: 0.3,
                fill: 'origin',
                spanGaps: true,
                stack: 'battery_soc_stack'
            });
        });
    } else {
        const data = sortedTimestamps.map(ts => {
            const b = bucketMap.get(ts);
            let totalKwh = 0;
            let hasAny = false;
            for (const [topic, list] of b.batterySocMap.entries()) {
                if (list.length > 0) {
                    const avgSoc = list.reduce((acc, v) => acc + v, 0) / list.length;
                    const invName = getInverterFromTopicOrName(topic, typeof currentConfig !== 'undefined' ? currentConfig : null);
                    const capKwh = getInverterCapacityKwh(invName, typeof currentConfig !== 'undefined' ? currentConfig : null) || 10.0;
                    totalKwh += capKwh * (avgSoc / 100.0);
                    hasAny = true;
                }
            }
            return hasAny ? parseFloat(totalKwh.toFixed(2)) : null;
        });
        batterySocDatasets.push({
            label: 'Battery Capacity (kWh)',
            data: data,
            borderColor: 'hsl(145, 100%, 45%)',
            backgroundColor: 'rgba(16, 185, 129, 0.05)',
            borderWidth: 2,
            pointRadius: 0,
            pointHoverRadius: 4,
            tension: 0.3,
            fill: true
        });
    }

    // Build Battery Power Datasets (stacked per battery topic)
    const batteryPowerDatasets = [];
    const powerHues = [280, 310, 250, 330, 230];
    if (batteryPowerTopics.length > 0) {
        batteryPowerTopics.forEach((topic, idx) => {
            const hue = powerHues[idx % powerHues.length];
            const data = sortedTimestamps.map(ts => {
                const b = bucketMap.get(ts);
                const list = b.batteryPowerMap.get(topic) || [];
                return list.length > 0 ? parseFloat((list.reduce((acc, v) => acc + v, 0) / list.length / 1000.0).toFixed(2)) : 0;
            });
            let displayLabel = topic.replace('/Battery Power', '').replace(' Power', '');
            batteryPowerDatasets.push({
                label: displayLabel,
                data: data,
                borderColor: `hsl(${hue}, 80%, 65%)`,
                backgroundColor: `hsla(${hue}, 80%, 65%, 0.35)`,
                borderWidth: 1.5,
                pointRadius: 0,
                pointHoverRadius: 4,
                tension: 0.3,
                fill: 'origin',
                stack: 'battery_power_stack'
            });
        });
    } else {
        const data = sortedTimestamps.map(ts => {
            const b = bucketMap.get(ts);
            let totalSum = 0;
            for (const list of b.batteryPowerMap.values()) {
                if (list.length > 0) {
                    totalSum += list.reduce((acc, v) => acc + v, 0) / list.length;
                }
            }
            return parseFloat((totalSum / 1000.0).toFixed(2));
        });
        batteryPowerDatasets.push({
            label: 'Battery Power (kW)',
            data: data,
            borderColor: 'hsl(280, 80%, 65%)',
            backgroundColor: 'transparent',
            borderWidth: 2,
            pointRadius: 0,
            pointHoverRadius: 4,
            tension: 0.3,
            fill: false
        });
    }

    // Helper to create stacked or non-stacked chart config
    const stackedCharts = [
        { id: 'chart-history-solar', key: 'solar', datasets: solarDatasets, unit: 'kW', stacked: true },
        { id: 'chart-history-battery-soc', key: 'batterySoc', datasets: batterySocDatasets, unit: 'kWh', stacked: true },
        { id: 'chart-history-battery-power', key: 'batteryPower', datasets: batteryPowerDatasets, unit: 'kW', stacked: true }
    ];

    for (const cfg of stackedCharts) {
        const canvas = document.getElementById(cfg.id);
        if (!canvas) continue;
        const ctx = canvas.getContext('2d');
        if (historyChartInstances[cfg.key]) historyChartInstances[cfg.key].destroy();

        historyChartInstances[cfg.key] = new Chart(ctx, {
            type: 'line',
            data: { labels: labels, datasets: cfg.datasets },
            options: {
                responsive: true,
                maintainAspectRatio: false,
                interaction: { mode: 'index', intersect: false },
                plugins: {
                    legend: {
                        display: cfg.datasets.length > 1,
                        position: 'top',
                        labels: { color: textColor, font: { family: 'Outfit', size: 11 } }
                    },
                    tooltip: {
                        backgroundColor: 'rgba(22, 26, 49, 0.95)',
                        titleColor: '#fff',
                        titleFont: { family: 'Outfit', size: 13, weight: '600' },
                        bodyColor: '#f0f2fd',
                        bodyFont: { family: 'Outfit', size: 12 },
                        borderColor: 'rgba(255, 255, 255, 0.1)',
                        borderWidth: 1,
                        padding: 10,
                        cornerRadius: 8,
                        callbacks: {
                            label: function(context) {
                                let label = context.dataset.label || '';
                                if (label) label += ': ';
                                if (context.parsed.y !== null) {
                                    label += cfg.unit === '%' ? context.parsed.y.toFixed(1) + '%' : context.parsed.y.toFixed(2) + ' ' + (cfg.unit || 'kW');
                                }
                                return label;
                            }
                        }
                    }
                },
                scales: {
                    x: {
                        stacked: true,
                        grid: { color: gridColor, borderColor: gridColor },
                        ticks: { color: textColor, font: { family: 'Outfit', size: 10 }, maxTicksLimit: 24 }
                    },
                    y: {
                        stacked: true,
                        grid: { color: gridColor, borderColor: gridColor },
                        ticks: { color: textColor, font: { family: 'Outfit', size: 11 } }
                    }
                }
            }
        });
    }

    // Render Remaining Line Metric Charts (Grid Power & House Usage)
    const lineConfigs = [
        { id: 'chart-history-grid-power', key: 'gridPower', label: 'Grid Power (kW)', color: 'hsl(200, 100%, 50%)', data: gridPowerData, unit: 'kW' },
        { id: 'chart-history-house-usage', key: 'houseUsage', label: 'Household Usage (kW)', color: 'hsl(350, 100%, 60%)', data: houseUsageData, unit: 'kW' }
    ];

    for (const cfg of lineConfigs) {
        const canvas = document.getElementById(cfg.id);
        if (!canvas) continue;
        const ctx = canvas.getContext('2d');
        if (historyChartInstances[cfg.key]) historyChartInstances[cfg.key].destroy();

        const isGridPower = cfg.key === 'gridPower';
        const isHouseUsage = cfg.key === 'houseUsage';
        const datasetObj = {
            label: cfg.label,
            data: cfg.data,
            borderWidth: 2,
            pointRadius: 0,
            pointHoverRadius: 4,
            tension: 0.3,
            fill: isGridPower ? 'origin' : (isHouseUsage ? 'origin' : false)
        };

        if (isGridPower) {
            datasetObj.segment = {
                borderColor: ctx => {
                    const val = (ctx.p0.parsed.y + ctx.p1.parsed.y) / 2;
                    return val < 0 ? 'hsl(145, 100%, 45%)' : 'hsl(350, 100%, 60%)';
                },
                backgroundColor: ctx => {
                    const val = (ctx.p0.parsed.y + ctx.p1.parsed.y) / 2;
                    return val < 0 ? 'hsla(145, 100%, 45%, 0.25)' : 'hsla(350, 100%, 60%, 0.25)';
                }
            };
        } else if (isHouseUsage) {
            const validData = cfg.data.filter(v => v !== null && !isNaN(v));
            const maxVal = validData.length > 0 ? Math.max(...validData, 3.0) : 6.0;
            const getUsageHue = val => {
                const ratio = Math.min(Math.max(val / Math.min(maxVal, 8.0), 0), 1);
                return 145 - ratio * 155; // 145 (Green) -> 0/350 (Red)
            };
            datasetObj.segment = {
                borderColor: ctx => {
                    const val = (ctx.p0.parsed.y + ctx.p1.parsed.y) / 2;
                    const hue = getUsageHue(val);
                    return `hsl(${hue}, 100%, 48%)`;
                },
                backgroundColor: ctx => {
                    const val = (ctx.p0.parsed.y + ctx.p1.parsed.y) / 2;
                    const hue = getUsageHue(val);
                    return `hsla(${hue}, 100%, 48%, 0.2)`;
                }
            };
        } else {
            datasetObj.borderColor = cfg.color;
            datasetObj.backgroundColor = 'transparent';
        }

        historyChartInstances[cfg.key] = new Chart(ctx, {
            type: 'line',
            data: {
                labels: labels,
                datasets: [datasetObj]
            },
            options: {
                responsive: true,
                maintainAspectRatio: false,
                interaction: { mode: 'index', intersect: false },
                plugins: {
                    legend: { display: false },
                    tooltip: {
                        backgroundColor: 'rgba(22, 26, 49, 0.95)',
                        titleColor: '#fff',
                        titleFont: { family: 'Outfit', size: 13, weight: '600' },
                        bodyColor: '#f0f2fd',
                        bodyFont: { family: 'Outfit', size: 12 },
                        borderColor: 'rgba(255, 255, 255, 0.1)',
                        borderWidth: 1,
                        padding: 10,
                        cornerRadius: 8,
                        callbacks: {
                            label: function(context) {
                                let label = context.dataset.label || '';
                                if (label) label += ': ';
                                if (context.parsed.y !== null) {
                                    const val = context.parsed.y;
                                    if (isGridPower) {
                                        const typeStr = val < 0 ? ' (Feed-in)' : val > 0 ? ' (Usage)' : '';
                                        label += val.toFixed(2) + ' kW' + typeStr;
                                    } else {
                                        label += val.toFixed(2) + ' kW';
                                    }
                                }
                                return label;
                            }
                        }
                    }
                },
                scales: {
                    x: {
                        grid: { color: gridColor, borderColor: gridColor },
                        ticks: { color: textColor, font: { family: 'Outfit', size: 10 }, maxTicksLimit: 24 }
                    },
                    y: {
                        grid: { color: gridColor, borderColor: gridColor },
                        ticks: { color: textColor, font: { family: 'Outfit', size: 11 } }
                    }
                }
            }
        });
    }

    // Remove loading pulse after render
    ['chart-history-solar', 'chart-history-battery-soc', 'chart-history-battery-power', 'chart-history-grid-power', 'chart-history-house-usage'].forEach(id => {
        const el = document.getElementById(id);
        if (el) {
            const card = el.closest('.glass-card');
            if (card) card.classList.remove('graph-loading-pulse');
            el.classList.remove('graph-loading-pulse');
        }
    });
}
