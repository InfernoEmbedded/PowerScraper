# FoxESS Hybrid & Storage Inverter Modbus Protocol Specification

This document details the Modbus communication protocol, connection specifications, and register maps for FoxESS inverters (H1, AC1, AIO, H3, H3-Pro, H3-Smart, KH, and related series).

---

## 1. Primary Protocol Documentation Sources

### Official FoxESS Specifications
* **Official Protocol Manual**: `FoxESS Modbus Protocol (V1.05.04.00)` (Release date: 2025-12-15) and `V1.05.03.00`.
  * Preserved in community archives such as [wimb0/home-assistant-nextenergy-battery-modbus](https://github.com/wimb0/home-assistant-nextenergy-battery-modbus) (`FoxESS Modbus Protocol--20251215 (V1.05.04.00).pdf`).
  * Covers modern unified register maps for **H3-Pro, H3-Smart, KH, H1-G2, and commercial storage inverters**.
* **Storage Inverter Modbus TCP Protocol**: `Energy Storage Inverter Modbus TCP Communication protocols for FOXESS` and `Fox AIO H1 Modbus 2023`.
  * Archived on GitHub under [nathanmarlor/foxess_modbus/files](https://github.com/nathanmarlor/foxess_modbus/wiki/Protocol-Documents).

### Open-Source Reference Implementations
* **[nathanmarlor/foxess_modbus](https://github.com/nathanmarlor/foxess_modbus)**: The gold-standard open-source integration for Home Assistant. Contains complete reverse-engineered profiles and entity tables across all FoxESS firmware versions:
  * Inverter Profiles: [`inverter_profiles.py`](https://github.com/nathanmarlor/foxess_modbus/blob/main/custom_components/foxess_modbus/inverter_profiles.py)
  * Entity & Register Maps: [`entities/entity_descriptions.py`](https://github.com/nathanmarlor/foxess_modbus/blob/main/custom_components/foxess_modbus/entities/entity_descriptions.py)
  * Hardware Wiring & Setup Wiki: [`foxess_modbus/wiki`](https://github.com/nathanmarlor/foxess_modbus/wiki)
* **[joverell/foxess-modbus](https://github.com/joverell/foxess-modbus)**: Standalone async Python client library with framing pacing and buffer protections.

---

## 2. General Protocol & Communication Parameters

### Physical Connection (RS485)
* **Connector**: Located on the bottom underside of the inverter (marked `METER / CT / RS485` or `COMM`).
  * **H1 (8-pin round connector)**: Pin `4` = `RS485-A`, Pin `3` = `RS485-B`.
  * **H1-G2 / KH (16-pin square connector)**: Pin `4` = `RS485-A`, Pin `3` = `RS485-B`.
  * **H3 (8-pin/16-pin connector)**: Pin `1` = `RS485-A` (Logger A), Pin `2` = `RS485-B` (Logger B). *(Caution: Do not connect to Meter RS485 pins).*
* **Serial Parameters**:
  * **Baud Rate**: `9600` bps (default on H1/H3/KH RS485; some commercial setups use `19200` or `115200`).
  * **Data Bits**: `8`
  * **Stop Bits**: `1`
  * **Parity**: `None`
  * **Default Slave Address / Unit ID**: `247` (`0xF7`) on RS485 (configurable via inverter LCD under *Settings -> Communication -> RS485 -> Device ID*; password `0000`). Some setups default to `1`.

### Modbus TCP Connection
* Connected via an RS485-to-Ethernet gateway (e.g. Waveshare RS485 to ETH, USR-TCP232, Elfin EW11) or native LAN module.
* **TCP Port**: `502`
* **Unit ID**: Passed through from RTU, typically `247` or `1`.

### Hardware Constraints & Timing Rules
> [!IMPORTANT]
> **FIFO Buffer Span Limit (`max_span <= 8`)**:
> Many FoxESS microcontrollers (especially H1 and KH series) have small serial input buffers. Attempting to query large register spans (e.g. > 8 to 16 registers at once) will cause timeouts or silent dropped responses. Telemetry queries should be broken into chunks of $\le 8$ registers.
>
> **Pacing**:
> Maintain an inter-frame delay of $\ge 50\text{–}100\text{ ms}$ between sequential Modbus queries.

---

## 3. Register Architectures

FoxESS inverters belong to two primary register architectures:
1. **Modern Architecture (H3-Pro, H3-Smart, KH, H1-G2, V1.05+ official spec)**: Predominantly uses **Holding Registers (`0x03`)** across `30000..49000`.
2. **Classic Residential Architecture (H1 G1, AC1, AIO-H1, H3 G1)**: Uses **Input Registers (`0x04`)** starting at `11000` (or holding registers starting at `31000` on LAN/newer firmware) for telemetry, and **Holding Registers (`0x03` / `0x06` / `0x10`)** starting at `41000` for control.

---

## 4. Classic Architecture (H1-G1, AC1, AIO-H1, H3) Register Map

### Read Telemetry (Input Registers - `0x04`, or Holding Registers `0x03` at `31000 + offset`)

| Register (Input `0x04`) | Register (Holding `0x03`) | Metric | Unit | Scale | Data Type | Description |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| `11000` | `31000` | PV1 Voltage | V | `0.1` | `uint16` | String 1 Voltage |
| `11001` | `31001` | PV1 Current | A | `0.1` | `uint16` | String 1 Current |
| `11002` | `31002` | PV1 Power | W | `1` | `uint16` | String 1 Generation Power |
| `11003` | `31003` | PV2 Voltage | V | `0.1` | `uint16` | String 2 Voltage |
| `11004` | `31004` | PV2 Current | A | `0.1` | `uint16` | String 2 Current |
| `11005` | `31005` | PV2 Power | W | `1` | `uint16` | String 2 Generation Power |
| `11008` | `31022` | Battery Power | W | `1` | `int16` | Battery power (positive = charge, negative = discharge) |
| `11009` | `31009` | Grid Voltage | V | `0.1` | `uint16` | AC Grid Voltage (R-phase) |
| `11010` | `31010` | Inverter Current | A | `0.1` | `int16` | AC Inverter Current |
| `11011` | `31011` | Inverter Power | W | `1` | `int16` | Inverter Output Power |
| `11014` | `31014` | Grid Frequency | Hz | `0.01`| `uint16` | AC Grid Frequency |
| `11021` | `31021` | Grid Meter/CT Power | W | `1` | `int16` | Power at meter (positive = import, negative = export) |
| `11023` | `31023` | Load Power | W | `1` | `uint16` | House consumption |
| `11024` | `31024` | Inverter Temp | ℃ | `1` | `int16` | Internal heatsink temperature |
| `11025` | `31025` | Ambient Temp | ℃ | `1` | `int16` | Ambient temperature |
| `11035` | `31035` | Battery Current | A | `0.1` | `int16` | Battery terminal current |
| `11036` | `31036` | Battery SoC | % | `1` | `uint16` | State of charge (0–100%) |
| `11037` | `31037` | Battery Voltage | V | `0.1` | `uint16` | Battery terminal voltage |
| `11056` | `31056` | Inverter State | - | `1` | `uint16` | 0=Waiting, 1=Checking, 2=On-Grid, 3=Fault, 4=Permanent Fault |

### Control & Configuration (Holding Registers - `0x03` Read / `0x06` Write)

| Register | Name | Range | Description |
| :--- | :--- | :--- | :--- |
| `41000` | Work Mode | `0..2` | `0` = Self Use, `1` = Feed-in First, `2` = Back-up |
| `41001` | Force Charge 1 Enable | `0..1` | `0` = Disabled, `1` = Enabled |
| `41002` | Force Charge 1 Start | - | Combined hour/min (e.g. `(Hour << 8) \| Min`) |
| `41003` | Force Charge 1 End | - | Combined hour/min (e.g. `(Hour << 8) \| Min`) |
| `41009` | Min SoC | `10..100` (%) | Minimum reserve SoC on battery discharge |
| `41010` | Min SoC (On Grid) | `10..100` (%) | Minimum reserve SoC while grid connected |
| `41011` | Max SoC | `10..100` (%) | Maximum charge target SoC |

---

## 5. Modern Architecture (H3-Pro, H3-Smart, KH, V1.05 Spec) Register Map

All registers below are **Holding Registers** queried with function code `0x03` and written with `0x06` / `0x10`.

### Inverter Identification & Versions

| Register | Number | Type | Description |
| :--- | :--- | :--- | :--- |
| `30000` | 16 | String | Model Name |
| `30016` | 16 | String | Serial Number (SN) |
| `30032` | 16 | String | Manufacturer ID (MFG ID) |
| `36001` | 1 | `uint16` | Master Firmware Version |
| `36002` | 1 | `uint16` | Slave Firmware Version |
| `36003` | 1 | `uint16` | Manager (ARM) Firmware Version |

### Battery / BMS Status (37609–37636)

| Register | Number | Unit | Scale | Type | Description |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `37609` | 1 | V | `0.1` | `int16` | BMS Battery Voltage |
| `37610` | 1 | A | `0.1` | `int16` | BMS Battery Current (>0 charging, <0 discharging) |
| `37611` | 1 | ℃ | `1` | `int16` | BMS Battery Temperature |
| `37612` | 1 | % | `1` | `uint16` | BMS Battery State of Charge (SoC) |
| `37624` | 1 | % | `1` | `uint16` | BMS Battery State of Health (SoH) |

### Real-Time Solar & Grid Telemetry (39000–39150)

| Register | Number | Unit | Scale | Type | Description |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `39000` | 2 | - | `1` | `uint32` | Protocol Version (e.g. `0x01050400`) |
| `39063` | 1 | - | `1` | `uint16` | Status 1 (bit0: Standby, bit2: Operation, bit6: Fault) |
| `39065` | 2 | - | `1` | `uint32` | Status 3 (bit0: `0` = Grid-tied, `1` = Off-grid) |
| `39070` | 1 | V | `0.1` | `int16` | PV1 Voltage |
| `39071` | 1 | A | `0.01`| `int16` | PV1 Current |
| `39072` | 1 | V | `0.1` | `int16` | PV2 Voltage |
| `39073` | 1 | A | `0.01`| `int16` | PV2 Current |
| `39118` | 2 | W | `1` | `int32` | Total PV Generation Power |
| `39123` | 1 | V | `0.1` | `int16` | Grid R-Phase Voltage |
| `39124` | 1 | V | `0.1` | `int16` | Grid S-Phase Voltage (Three Phase) |
| `39125` | 1 | V | `0.1` | `int16` | Grid T-Phase Voltage (Three Phase) |
| `39126` | 2 | A | `0.001`| `int32`| Inverter R-Phase Current |
| `39134` | 2 | W | `1` | `int32` | Inverter Active Power (Total AC output) |
| `39139` | 1 | Hz | `0.01`| `int16` | Grid Frequency |

### Energy Totals (39600–39650)

| Register | Number | Unit | Scale | Type | Description |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `39601` | 2 | kWh | `0.01`| `uint32` | Total PV Generation Lifetime |
| `39603` | 2 | kWh | `0.01`| `uint32` | PV Generation Today |
| `39605` | 2 | kWh | `0.01`| `uint32` | Total Battery Charge Energy Lifetime |
| `39607` | 2 | kWh | `0.01`| `uint32` | Battery Charge Energy Today |
| `39609` | 2 | kWh | `0.01`| `uint32` | Total Battery Discharge Energy Lifetime |
| `39611` | 2 | kWh | `0.01`| `uint32` | Battery Discharge Energy Today |
| `39613` | 2 | kWh | `0.01`| `uint32` | Total Energy Exported to Grid Lifetime |
| `39615` | 2 | kWh | `0.01`| `uint32` | Energy Exported to Grid Today |
| `39617` | 2 | kWh | `0.01`| `uint32` | Total Energy Imported from Grid Lifetime |
| `39619` | 2 | kWh | `0.01`| `uint32` | Energy Imported from Grid Today |
| `39629` | 2 | kWh | `0.01`| `uint32` | Total Load Consumption Lifetime |
| `39631` | 2 | kWh | `0.01`| `uint32` | Load Consumption Today |

### Remote Control & Power Dispatch (46000–46620)

| Register | Number | Unit | Scale | Type | Description |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `46001` | 1 | - | `1` | `uint16` | **Remote Control Control Register**: <br>• Bit 0: Remote Control Enable (`1` = Enable)<br>• Bit 1: Positive direction (`0` = generation, `1` = consumption)<br>• Bits 3:2: Target (`00` = AC, `01` = Battery, `10` = Grid CT) |
| `46002` | 1 | s | `1` | `uint16` | Remote Control Timeout Setting (seconds) |
| `46003` | 2 | W | `1` | `int32` | Remote Active Power Command (written across `46003` & `46004`) |
| `46007` | 1 | s | `1` | `uint16` | Remote Timeout Countdown |
| `46018` | 2 | W | `1` | `int32` | Max Available Discharge Power (Read-Only) |
| `46020` | 2 | W | `1` | `int32` | Max Available Charge Power (Read-Only) |
| `46609` | 1 | % | `1` | `uint16` | Min SoC setting |
| `46610` | 1 | % | `1` | `uint16` | Max SoC setting |
| `49203` | 1 | - | `1` | `uint16` | Work Mode (`1` = Self Use, `2` = Feed-in First, `3` = Back-up) |

---

## 6. Controlling FoxESS Inverters (Write Operations)

FoxESS supports two control mechanisms: **Dynamic Active Power Dispatch** (real-time remote control with a watchdog heartbeat, ideal for PowerScraper / Home Assistant automations) and **Static Mode / Schedule Configuration** (work modes, SoC limits, and scheduled force charge periods).

### A. Dynamic Active Power Control (Heartbeat / Watchdog Control)
This mode allows continuous real-time modulation of inverter battery charge/discharge rates without wearing out EEPROM flash memory.

#### Modern Architecture (H3-Pro, H3-Smart, KH newer FW):
1. **Enable Remote Control (`46001`)**:
   * Set Bit 0 to `1` (Enable).
   * Set Bits 3:2 to select the control target:
     * `00` (0): AC Output
     * `01` (4): Battery
     * `10` (8): Grid (CT / Meter zero-export target)
   * Example: `0x0005` (Enable remote control, target = Battery).
2. **Watchdog Heartbeat Timeout (`46002`)**:
   * Write timeout in seconds (e.g. `30` or `60`).
   * The host must periodically refresh the power command before this timer counts down to 0, otherwise the inverter safely reverts to autonomous operation.
3. **Active Power Command (`46003` & `46004`)**:
   * 32-bit signed integer (`int32`) in Watts.
   * Little-endian word order (`46004` high word, `46003` low word).
   * Positive value = Discharge / Export; Negative value = Charge / Import.
4. **Disable Remote Control**:
   * Write `0` to register `46001`.

#### Classic Architecture (H1-G1, AC1, AIO-H1, KH, H3):
1. **Enable Remote Control (`44000`)**:
   * Write `1` to holding register `44000`.
2. **Watchdog Heartbeat Timeout (`44001`)**:
   * Write watchdog interval in seconds (e.g. `30` or `60`).
3. **Active Power Command (`44002`)**:
   * **H1 / AC1 / KH**: Single 16-bit signed integer (`int16`) in Watts at register `44002`.
     * Positive = Discharge / Export; Negative = Charge / Import.
   * **H3 (Three Phase)**: 32-bit signed integer (`int32`) across `[44003, 44002]`.
4. **Disable Remote Control**:
   * Write `0` to register `44000`.

---

### B. Static Configuration & Scheduling Registers

> [!WARNING]
> Configuration registers (like Work Mode and Min SoC) are written to internal non-volatile memory (EEPROM). To prevent premature flash wear, avoid polling writes to these registers on every control cycle; only write when the target configuration actually changes.

#### 1. Operating Work Mode
* **Classic (H1 / H3 / KH)**: Register `41000` (`uint16`):
  * `0`: Self Use (Normal solar self-consumption)
  * `1`: Feed-in First (Prioritize export to grid)
  * `2`: Back-up (Maintain battery reserve for grid outages)
* **Modern (H3-Pro / H3-Smart)**: Register `49203` (`uint16`):
  * `1`: Self Use
  * `2`: Feed-in First
  * `3`: Back-up

#### 2. Battery State of Charge (SoC) Bounds
* **Classic (H1 / H3 / KH)**:
  * Register `41009`: **Min SoC** (`10..100` %)
  * Register `41010`: **Min SoC on Grid** (`10..100` %)
  * Register `41011`: **Max SoC** (`10..100` %)
* **Modern (H3-Pro / H3-Smart)**:
  * Register `46609`: **Min SoC** (`10..100` %)
  * Register `46610`: **Max SoC** (`10..100` %)

#### 3. Scheduled Force Charge / Discharge Periods
* **Classic (H1 / H3)**:
  * **Period 1**:
    * `41001`: Enable Force Charge (`0` = Off, `1` = On)
    * `41002`: Start Time (`(Hour << 8) | Minute`)
    * `41003`: End Time (`(Hour << 8) | Minute`)
  * **Period 2**:
    * `41004`: Enable Force Charge (`0` = Off, `1` = On)
    * `41005`: Start Time (`(Hour << 8) | Minute`)
    * `41006`: End Time (`(Hour << 8) | Minute`)
* **Modern (H3-Pro / H3-Smart / V1.05 Spec)**:
  * `48000`: Time Mode Flag (`0` = Disable, `1` = Enable)
  * For slot $N$ ($1 \le N \le 96$):
    * `48010 + 10*(N-1)`: Slot $N$ Enable (`0` = Disable, `1` = Enable)
    * `48011 + 10*(N-1)`: Start Time (`(Hour << 8) | Minute`)
    * `48012 + 10*(N-1)`: End Time (`(Hour << 8) | Minute`)

