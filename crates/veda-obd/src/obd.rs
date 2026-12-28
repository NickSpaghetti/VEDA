//! Minimal SAE J1979 (OBD-II Mode 01 & Mode 09) and ISO 14229-1 (UDS Mode 22) probe layer.

use std::fmt;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::ObdError;
use crate::transport::{CanBus, ObdTransport};

/// Default functional OBD-II request CAN identifier.
pub const OBD2_FUNCTIONAL_TX_ID: u32 = 0x07DF;
/// Default PCM physical request CAN identifier.
pub const PCM_PHYSICAL_TX_ID: u32 = 0x07E0;
/// Default PCM physical response CAN identifier.
pub const PCM_PHYSICAL_RX_ID: u32 = 0x07E8;

/// Redacted Vehicle Identification Number that never prints raw trailing serial digits.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedactedVin {
    masked: String,
}

impl RedactedVin {
    /// Constructs a redacted VIN from a 17-character ASCII VIN, masking the final 6 digits.
    #[must_use]
    pub fn from_raw(raw: &str) -> Self {
        let clean: String = raw
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|c| c.to_ascii_uppercase())
            .collect();
        let masked = if clean.len() >= 11 {
            format!("{}******", &clean[..11])
        } else if clean.is_empty() {
            "*****************".to_owned()
        } else {
            let keep = clean.len().saturating_sub(4).min(6);
            format!("{}******", &clean[..keep])
        };
        Self { masked }
    }

    /// Returns the masked VIN string safe for logs, UI, and JSON output.
    #[must_use]
    pub fn as_masked(&self) -> &str {
        &self.masked
    }
}

impl fmt::Display for RedactedVin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.masked)
    }
}

impl fmt::Debug for RedactedVin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "RedactedVin({:?})", self.masked)
    }
}

/// Supported Mode 01 diagnostic PIDs (standard SAE J1979 numeric catalog `0x00..=0x7F`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Mode01Pid {
    /// PID `0x00`: Supported PIDs `[01..=20]` bitmask.
    SupportedPids01To20,
    /// PID `0x01`: Monitor status since DTCs cleared (bits 0..6 = stored DTC count).
    MonitorStatusDtcCount,
    /// PID `0x03`: Fuel system status (Bank 1 status bitmask: `2` = closed loop, `4` = CL-fault).
    FuelSystemStatus,
    /// PID `0x04`: Calculated engine load (`%`).
    CalculatedLoadPct,
    /// PID `0x05`: Engine coolant temperature (`°C`).
    CoolantTempC,
    /// PID `0x06`: Short-term fuel trim Bank 1 (`%`).
    StftBank1Pct,
    /// PID `0x07`: Long-term fuel trim Bank 1 (`%`).
    LtftBank1Pct,
    /// PID `0x08`: Short-term fuel trim Bank 2 (`%`).
    StftBank2Pct,
    /// PID `0x09`: Long-term fuel trim Bank 2 (`%`).
    LtftBank2Pct,
    /// PID `0x0A`: Fuel pressure gauge (`kPa`).
    FuelPressureKpa,
    /// PID `0x0B`: Intake manifold absolute pressure (`kPa`).
    IntakeMapKpa,
    /// PID `0x0C`: Engine speed (`RPM`).
    EngineRpm,
    /// PID `0x0D`: Vehicle speed (`km/h`).
    VehicleSpeedKmh,
    /// PID `0x0E`: Timing advance (`deg` before TDC).
    TimingAdvanceDeg,
    /// PID `0x0F`: Intake air temperature (`°C`).
    IntakeAirTempC,
    /// PID `0x10`: Mass air flow rate (`g/s`).
    MafGramsPerSec,
    /// PID `0x11`: Throttle position (`%`).
    ThrottlePositionPct,
    /// PID `0x14`: Narrowband O2 Bank 1 Sensor 1 voltage (`V`).
    O2SensorB1S1VoltageV,
    /// PID `0x15`: Narrowband O2 Bank 1 Sensor 2 voltage (`V`).
    O2SensorB1S2VoltageV,
    /// PID `0x18`: Narrowband O2 Bank 2 Sensor 1 voltage (`V`).
    O2SensorB2S1VoltageV,
    /// PID `0x19`: Narrowband O2 Bank 2 Sensor 2 voltage (`V`).
    O2SensorB2S2VoltageV,
    /// PID `0x1F`: Run time since engine start (`s`).
    RunTimeSinceStartSec,
    /// PID `0x21`: Distance traveled with MIL on (`km`).
    DistanceWithMilKm,
    /// PID `0x22`: Fuel rail pressure relative to manifold vacuum (`kPa`).
    FuelRailRelPressureKpa,
    /// PID `0x23`: Fuel rail gauge pressure (`kPa`).
    FuelRailGaugePressureKpa,
    /// PID `0x24`: Wideband O2 Bank 1 Sensor 1 equivalence ratio (`lambda`, voltage type).
    WidebandO2B1S1LambdaVoltage,
    /// PID `0x28`: Wideband O2 Bank 2 Sensor 1 equivalence ratio (`lambda`, voltage type).
    WidebandO2B2S1LambdaVoltage,
    /// PID `0x2C`: Commanded EGR (`%`).
    CommandedEgrPct,
    /// PID `0x2D`: EGR error (`%`).
    EgrErrorPct,
    /// PID `0x2E`: Commanded evaporative purge (`%`).
    EvapPurgePct,
    /// PID `0x2F`: Fuel tank level input (`%`).
    FuelLevelPct,
    /// PID `0x30`: Warm-ups since DTCs cleared.
    WarmupsSinceClearCount,
    /// PID `0x31`: Distance traveled since DTCs cleared (`km`).
    DistanceSinceClearKm,
    /// PID `0x32`: Evaporative system vapor pressure (`Pa`).
    EvapVaporPressurePa,
    /// PID `0x33`: Absolute barometric pressure (`kPa`).
    BarometricPressureKpa,
    /// PID `0x34`: Wideband O2 Bank 1 Sensor 1 equivalence ratio (`lambda`, current type).
    WidebandO2B1S1LambdaCurrent,
    /// PID `0x38`: Wideband O2 Bank 2 Sensor 1 equivalence ratio (`lambda`, current type).
    WidebandO2B2S1LambdaCurrent,
    /// PID `0x3C`: Catalyst temperature Bank 1 Sensor 1 (`°C`).
    CatalystTempB1S1C,
    /// PID `0x3D`: Catalyst temperature Bank 2 Sensor 1 (`°C`).
    CatalystTempB2S1C,
    /// PID `0x3E`: Catalyst temperature Bank 1 Sensor 2 (`°C`).
    CatalystTempB1S2C,
    /// PID `0x42`: Control module voltage (`V`).
    ControlModuleVoltageV,
    /// PID `0x43`: Absolute load value (`%`).
    AbsoluteLoadPct,
    /// PID `0x44`: Commanded air-fuel equivalence ratio (`lambda`).
    CommandedLambda,
    /// PID `0x45`: Relative throttle position (`%`).
    RelativeThrottlePct,
    /// PID `0x46`: Ambient air temperature (`°C`).
    AmbientAirTempC,
    /// PID `0x47`: Absolute throttle position B (`%`).
    AbsoluteThrottleBPct,
    /// PID `0x49`: Accelerator pedal position D (`%`).
    AccelPedalDPct,
    /// PID `0x4A`: Accelerator pedal position E (`%`).
    AccelPedalEPct,
    /// PID `0x4C`: Commanded throttle actuator control (`%`).
    CommandedThrottleActuatorPct,
    /// PID `0x52`: Ethanol fuel percentage (`%`).
    EthanolFuelPct,
    /// PID `0x59`: Fuel rail absolute pressure (`kPa`).
    FuelRailAbsPressureKpa,
    /// PID `0x5A`: Relative accelerator pedal position (`%`).
    RelativeAccelPedalPct,
    /// PID `0x5C`: Engine oil temperature (`°C`).
    EngineOilTempC,
    /// PID `0x5D`: Fuel injection timing (`deg`).
    FuelInjectionTimingDeg,
    /// PID `0x5E`: Engine fuel rate (`L/h`).
    EngineFuelRateLph,
    /// PID `0x61`: Driver's demand engine percent torque (`%`).
    DriverDemandTorquePct,
    /// PID `0x62`: Actual engine percent torque (`%`).
    ActualEngineTorquePct,
    /// PID `0x63`: Engine reference torque (`Nm`).
    EngineReferenceTorqueNm,
}

impl Mode01Pid {
    /// Returns every non-bitmask standard SAE J1979 Mode 01 PID supported by `veda-obd`.
    #[must_use]
    pub const fn all_standard() -> &'static [Self] {
        &[
            Self::MonitorStatusDtcCount,
            Self::FuelSystemStatus,
            Self::CalculatedLoadPct,
            Self::CoolantTempC,
            Self::StftBank1Pct,
            Self::LtftBank1Pct,
            Self::StftBank2Pct,
            Self::LtftBank2Pct,
            Self::FuelPressureKpa,
            Self::IntakeMapKpa,
            Self::EngineRpm,
            Self::VehicleSpeedKmh,
            Self::TimingAdvanceDeg,
            Self::IntakeAirTempC,
            Self::MafGramsPerSec,
            Self::ThrottlePositionPct,
            Self::O2SensorB1S1VoltageV,
            Self::O2SensorB1S2VoltageV,
            Self::O2SensorB2S1VoltageV,
            Self::O2SensorB2S2VoltageV,
            Self::RunTimeSinceStartSec,
            Self::DistanceWithMilKm,
            Self::FuelRailRelPressureKpa,
            Self::FuelRailGaugePressureKpa,
            Self::WidebandO2B1S1LambdaVoltage,
            Self::WidebandO2B2S1LambdaVoltage,
            Self::CommandedEgrPct,
            Self::EgrErrorPct,
            Self::EvapPurgePct,
            Self::FuelLevelPct,
            Self::WarmupsSinceClearCount,
            Self::DistanceSinceClearKm,
            Self::EvapVaporPressurePa,
            Self::BarometricPressureKpa,
            Self::WidebandO2B1S1LambdaCurrent,
            Self::WidebandO2B2S1LambdaCurrent,
            Self::CatalystTempB1S1C,
            Self::CatalystTempB2S1C,
            Self::CatalystTempB1S2C,
            Self::ControlModuleVoltageV,
            Self::AbsoluteLoadPct,
            Self::CommandedLambda,
            Self::RelativeThrottlePct,
            Self::AmbientAirTempC,
            Self::AbsoluteThrottleBPct,
            Self::AccelPedalDPct,
            Self::AccelPedalEPct,
            Self::CommandedThrottleActuatorPct,
            Self::EthanolFuelPct,
            Self::FuelRailAbsPressureKpa,
            Self::RelativeAccelPedalPct,
            Self::EngineOilTempC,
            Self::FuelInjectionTimingDeg,
            Self::EngineFuelRateLph,
            Self::DriverDemandTorquePct,
            Self::ActualEngineTorquePct,
            Self::EngineReferenceTorqueNm,
        ]
    }

    /// Returns the SAE J1979 PID byte.
    #[must_use]
    #[allow(clippy::too_many_lines)]
    pub const fn pid_byte(self) -> u8 {
        match self {
            Self::SupportedPids01To20 => 0x00,
            Self::MonitorStatusDtcCount => 0x01,
            Self::FuelSystemStatus => 0x03,
            Self::CalculatedLoadPct => 0x04,
            Self::CoolantTempC => 0x05,
            Self::StftBank1Pct => 0x06,
            Self::LtftBank1Pct => 0x07,
            Self::StftBank2Pct => 0x08,
            Self::LtftBank2Pct => 0x09,
            Self::FuelPressureKpa => 0x0A,
            Self::IntakeMapKpa => 0x0B,
            Self::EngineRpm => 0x0C,
            Self::VehicleSpeedKmh => 0x0D,
            Self::TimingAdvanceDeg => 0x0E,
            Self::IntakeAirTempC => 0x0F,
            Self::MafGramsPerSec => 0x10,
            Self::ThrottlePositionPct => 0x11,
            Self::O2SensorB1S1VoltageV => 0x14,
            Self::O2SensorB1S2VoltageV => 0x15,
            Self::O2SensorB2S1VoltageV => 0x18,
            Self::O2SensorB2S2VoltageV => 0x19,
            Self::RunTimeSinceStartSec => 0x1F,
            Self::DistanceWithMilKm => 0x21,
            Self::FuelRailRelPressureKpa => 0x22,
            Self::FuelRailGaugePressureKpa => 0x23,
            Self::WidebandO2B1S1LambdaVoltage => 0x24,
            Self::WidebandO2B2S1LambdaVoltage => 0x28,
            Self::CommandedEgrPct => 0x2C,
            Self::EgrErrorPct => 0x2D,
            Self::EvapPurgePct => 0x2E,
            Self::FuelLevelPct => 0x2F,
            Self::WarmupsSinceClearCount => 0x30,
            Self::DistanceSinceClearKm => 0x31,
            Self::EvapVaporPressurePa => 0x32,
            Self::BarometricPressureKpa => 0x33,
            Self::WidebandO2B1S1LambdaCurrent => 0x34,
            Self::WidebandO2B2S1LambdaCurrent => 0x38,
            Self::CatalystTempB1S1C => 0x3C,
            Self::CatalystTempB2S1C => 0x3D,
            Self::CatalystTempB1S2C => 0x3E,
            Self::ControlModuleVoltageV => 0x42,
            Self::AbsoluteLoadPct => 0x43,
            Self::CommandedLambda => 0x44,
            Self::RelativeThrottlePct => 0x45,
            Self::AmbientAirTempC => 0x46,
            Self::AbsoluteThrottleBPct => 0x47,
            Self::AccelPedalDPct => 0x49,
            Self::AccelPedalEPct => 0x4A,
            Self::CommandedThrottleActuatorPct => 0x4C,
            Self::EthanolFuelPct => 0x52,
            Self::FuelRailAbsPressureKpa => 0x59,
            Self::RelativeAccelPedalPct => 0x5A,
            Self::EngineOilTempC => 0x5C,
            Self::FuelInjectionTimingDeg => 0x5D,
            Self::EngineFuelRateLph => 0x5E,
            Self::DriverDemandTorquePct => 0x61,
            Self::ActualEngineTorquePct => 0x62,
            Self::EngineReferenceTorqueNm => 0x63,
        }
    }

    /// Resolves a known SAE J1979 Mode 01 PID from its byte value.
    #[must_use]
    #[allow(clippy::too_many_lines)]
    pub const fn from_byte(byte: u8) -> Option<Self> {
        match byte {
            0x00 => Some(Self::SupportedPids01To20),
            0x01 => Some(Self::MonitorStatusDtcCount),
            0x03 => Some(Self::FuelSystemStatus),
            0x04 => Some(Self::CalculatedLoadPct),
            0x05 => Some(Self::CoolantTempC),
            0x06 => Some(Self::StftBank1Pct),
            0x07 => Some(Self::LtftBank1Pct),
            0x08 => Some(Self::StftBank2Pct),
            0x09 => Some(Self::LtftBank2Pct),
            0x0A => Some(Self::FuelPressureKpa),
            0x0B => Some(Self::IntakeMapKpa),
            0x0C => Some(Self::EngineRpm),
            0x0D => Some(Self::VehicleSpeedKmh),
            0x0E => Some(Self::TimingAdvanceDeg),
            0x0F => Some(Self::IntakeAirTempC),
            0x10 => Some(Self::MafGramsPerSec),
            0x11 => Some(Self::ThrottlePositionPct),
            0x14 => Some(Self::O2SensorB1S1VoltageV),
            0x15 => Some(Self::O2SensorB1S2VoltageV),
            0x18 => Some(Self::O2SensorB2S1VoltageV),
            0x19 => Some(Self::O2SensorB2S2VoltageV),
            0x1F => Some(Self::RunTimeSinceStartSec),
            0x21 => Some(Self::DistanceWithMilKm),
            0x22 => Some(Self::FuelRailRelPressureKpa),
            0x23 => Some(Self::FuelRailGaugePressureKpa),
            0x24 => Some(Self::WidebandO2B1S1LambdaVoltage),
            0x28 => Some(Self::WidebandO2B2S1LambdaVoltage),
            0x2C => Some(Self::CommandedEgrPct),
            0x2D => Some(Self::EgrErrorPct),
            0x2E => Some(Self::EvapPurgePct),
            0x2F => Some(Self::FuelLevelPct),
            0x30 => Some(Self::WarmupsSinceClearCount),
            0x31 => Some(Self::DistanceSinceClearKm),
            0x32 => Some(Self::EvapVaporPressurePa),
            0x33 => Some(Self::BarometricPressureKpa),
            0x34 => Some(Self::WidebandO2B1S1LambdaCurrent),
            0x38 => Some(Self::WidebandO2B2S1LambdaCurrent),
            0x3C => Some(Self::CatalystTempB1S1C),
            0x3D => Some(Self::CatalystTempB2S1C),
            0x3E => Some(Self::CatalystTempB1S2C),
            0x42 => Some(Self::ControlModuleVoltageV),
            0x43 => Some(Self::AbsoluteLoadPct),
            0x44 => Some(Self::CommandedLambda),
            0x45 => Some(Self::RelativeThrottlePct),
            0x46 => Some(Self::AmbientAirTempC),
            0x47 => Some(Self::AbsoluteThrottleBPct),
            0x49 => Some(Self::AccelPedalDPct),
            0x4A => Some(Self::AccelPedalEPct),
            0x4C => Some(Self::CommandedThrottleActuatorPct),
            0x52 => Some(Self::EthanolFuelPct),
            0x59 => Some(Self::FuelRailAbsPressureKpa),
            0x5A => Some(Self::RelativeAccelPedalPct),
            0x5C => Some(Self::EngineOilTempC),
            0x5D => Some(Self::FuelInjectionTimingDeg),
            0x5E => Some(Self::EngineFuelRateLph),
            0x61 => Some(Self::DriverDemandTorquePct),
            0x62 => Some(Self::ActualEngineTorquePct),
            0x63 => Some(Self::EngineReferenceTorqueNm),
            _ => None,
        }
    }

    /// Canonical channel name compatible with `veda-core` CSV ingestion and deterministic analysis.
    #[must_use]
    #[allow(clippy::too_many_lines)]
    pub const fn canonical_name(self) -> &'static str {
        match self {
            Self::SupportedPids01To20 => "Supported PIDs 01-20",
            Self::MonitorStatusDtcCount => "# Of DTCs Stored In This ECU",
            Self::FuelSystemStatus => "Fuel System Status",
            Self::CalculatedLoadPct => "Calculated Load Value",
            Self::CoolantTempC => "Engine Coolant Temperature",
            Self::StftBank1Pct => "Short Term Fuel Trim Bank 1",
            Self::LtftBank1Pct => "Long Term Fuel Trim Bank 1",
            Self::StftBank2Pct => "Short Term Fuel Trim Bank 2",
            Self::LtftBank2Pct => "Long Term Fuel Trim Bank 2",
            Self::FuelPressureKpa => "Fuel Pressure",
            Self::IntakeMapKpa => "Intake Manifold Absolute Pressure",
            Self::EngineRpm => "Engine Speed",
            Self::VehicleSpeedKmh => "Vehicle Speed",
            Self::TimingAdvanceDeg => "Ignition Timing Advance",
            Self::IntakeAirTempC => "Intake Air Temperature",
            Self::MafGramsPerSec => "Mass Air Flow Rate",
            Self::ThrottlePositionPct => "Throttle Position",
            Self::O2SensorB1S1VoltageV => "Oxygen Sensor Output Voltage B1S1",
            Self::O2SensorB1S2VoltageV => "Oxygen Sensor Output Voltage B1S2",
            Self::O2SensorB2S1VoltageV => "Oxygen Sensor Output Voltage B2S1",
            Self::O2SensorB2S2VoltageV => "Oxygen Sensor Output Voltage B2S2",
            Self::RunTimeSinceStartSec => "Time Since Engine Start",
            Self::DistanceWithMilKm => "Distance Traveled While MIL Is Activated",
            Self::FuelRailRelPressureKpa => "Fuel Rail Relative Pressure",
            Self::FuelRailGaugePressureKpa => "Fuel Rail Pressure",
            Self::WidebandO2B1S1LambdaVoltage | Self::WidebandO2B1S1LambdaCurrent => {
                "Equivalence Ratio (Lambda) (B1-S1)"
            }
            Self::WidebandO2B2S1LambdaVoltage | Self::WidebandO2B2S1LambdaCurrent => {
                "Equivalence Ratio (Lambda) (B2-S1)"
            }
            Self::CommandedEgrPct => "Commanded EGR",
            Self::EgrErrorPct => "EGR Error",
            Self::EvapPurgePct => "Commanded Evaporative Purge",
            Self::FuelLevelPct => "Fuel Tank Level Input",
            Self::WarmupsSinceClearCount => "Number Of Warm-Ups Since DTCs Cleared",
            Self::DistanceSinceClearKm => "Distance Traveled Since DTCs Cleared",
            Self::EvapVaporPressurePa => "Evap System Vapor Pressure",
            Self::BarometricPressureKpa => "Barometric Pressure",
            Self::CatalystTempB1S1C => "Catalyst Temperature Bank 1, Sensor 1",
            Self::CatalystTempB2S1C => "Catalyst Temperature Bank 2, Sensor 1",
            Self::CatalystTempB1S2C => "Catalyst Temperature Bank 1, Sensor 2",
            Self::ControlModuleVoltageV => "Control Module Voltage",
            Self::AbsoluteLoadPct => "Absolute Load Value",
            Self::CommandedLambda => "Commanded Equivalence Ratio (Lambda)",
            Self::RelativeThrottlePct => "Relative Throttle Position",
            Self::AmbientAirTempC => "Ambient Air Temperature",
            Self::AbsoluteThrottleBPct => "Absolute Throttle Position B",
            Self::AccelPedalDPct => "Accelerator Pedal Position D",
            Self::AccelPedalEPct => "Accelerator Pedal Position E",
            Self::CommandedThrottleActuatorPct => "Commanded Throttle Actuator Control",
            Self::EthanolFuelPct => "Ethanol Fuel Percentage",
            Self::FuelRailAbsPressureKpa => "Fuel Rail Absolute Pressure",
            Self::RelativeAccelPedalPct => "Relative Accelerator Pedal Position",
            Self::EngineOilTempC => "Engine Oil Temperature",
            Self::FuelInjectionTimingDeg => "Fuel Injection Timing",
            Self::EngineFuelRateLph => "Engine Fuel Rate",
            Self::DriverDemandTorquePct => "Driver Demand Engine Torque",
            Self::ActualEngineTorquePct => "Actual Engine Torque",
            Self::EngineReferenceTorqueNm => "Engine Reference Torque",
        }
    }

    /// Canonical unit string for CSV column headers (`Name (Unit)`).
    #[must_use]
    pub const fn unit(self) -> &'static str {
        match self {
            Self::SupportedPids01To20 => "mask",
            Self::MonitorStatusDtcCount | Self::FuelSystemStatus | Self::WarmupsSinceClearCount => {
                ""
            }
            Self::CalculatedLoadPct
            | Self::StftBank1Pct
            | Self::LtftBank1Pct
            | Self::StftBank2Pct
            | Self::LtftBank2Pct
            | Self::ThrottlePositionPct
            | Self::CommandedEgrPct
            | Self::EgrErrorPct
            | Self::EvapPurgePct
            | Self::FuelLevelPct
            | Self::AbsoluteLoadPct
            | Self::RelativeThrottlePct
            | Self::AbsoluteThrottleBPct
            | Self::AccelPedalDPct
            | Self::AccelPedalEPct
            | Self::CommandedThrottleActuatorPct
            | Self::EthanolFuelPct
            | Self::RelativeAccelPedalPct
            | Self::DriverDemandTorquePct
            | Self::ActualEngineTorquePct => "%",
            Self::CoolantTempC
            | Self::IntakeAirTempC
            | Self::AmbientAirTempC
            | Self::CatalystTempB1S1C
            | Self::CatalystTempB2S1C
            | Self::CatalystTempB1S2C
            | Self::EngineOilTempC => "C",
            Self::FuelPressureKpa
            | Self::IntakeMapKpa
            | Self::FuelRailRelPressureKpa
            | Self::FuelRailGaugePressureKpa
            | Self::BarometricPressureKpa
            | Self::FuelRailAbsPressureKpa => "kPa",
            Self::EvapVaporPressurePa => "Pa",
            Self::EngineRpm => "rpm",
            Self::VehicleSpeedKmh => "km/h",
            Self::DistanceWithMilKm | Self::DistanceSinceClearKm => "km",
            Self::TimingAdvanceDeg | Self::FuelInjectionTimingDeg => "deg",
            Self::MafGramsPerSec => "g/s",
            Self::RunTimeSinceStartSec => "s",
            Self::ControlModuleVoltageV
            | Self::O2SensorB1S1VoltageV
            | Self::O2SensorB1S2VoltageV
            | Self::O2SensorB2S1VoltageV
            | Self::O2SensorB2S2VoltageV => "V",
            Self::WidebandO2B1S1LambdaVoltage
            | Self::WidebandO2B2S1LambdaVoltage
            | Self::WidebandO2B1S1LambdaCurrent
            | Self::WidebandO2B2S1LambdaCurrent
            | Self::CommandedLambda => "lambda",
            Self::EngineFuelRateLph => "L/h",
            Self::EngineReferenceTorqueNm => "Nm",
        }
    }

    /// Decodes the raw data bytes following `41 <pid>` (or `42 <pid> <frame>`) into a numeric value.
    ///
    /// # Errors
    /// Returns [`ObdError::Protocol`] if the data slice is too short for the PID.
    #[allow(clippy::too_many_lines)]
    pub fn decode(self, data: &[u8]) -> Result<f64, ObdError> {
        match self {
            Self::SupportedPids01To20 => {
                if data.len() < 4 {
                    return Err(ObdError::Protocol(
                        "PID 0x00 requires 4 data bytes".to_owned(),
                    ));
                }
                let mask = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
                Ok(f64::from(mask))
            }
            Self::MonitorStatusDtcCount => {
                let Some(&a) = data.first() else {
                    return Err(ObdError::Protocol(
                        "PID 0x01 (Monitor Status) requires at least 1 data byte".to_owned(),
                    ));
                };
                Ok(f64::from(a & 0x7F))
            }
            Self::CalculatedLoadPct
            | Self::ThrottlePositionPct
            | Self::CommandedEgrPct
            | Self::EvapPurgePct
            | Self::FuelLevelPct
            | Self::RelativeThrottlePct
            | Self::AbsoluteThrottleBPct
            | Self::AccelPedalDPct
            | Self::AccelPedalEPct
            | Self::CommandedThrottleActuatorPct
            | Self::EthanolFuelPct
            | Self::RelativeAccelPedalPct => {
                let Some(&a) = data.first() else {
                    return Err(ObdError::Protocol(
                        "percentage PID requires 1 data byte".to_owned(),
                    ));
                };
                Ok(f64::from(a) * 100.0 / 255.0)
            }
            Self::FuelSystemStatus | Self::WarmupsSinceClearCount => {
                let Some(&a) = data.first() else {
                    return Err(ObdError::Protocol(
                        "single-byte status/count PID requires 1 data byte".to_owned(),
                    ));
                };
                Ok(f64::from(a))
            }
            Self::O2SensorB1S1VoltageV
            | Self::O2SensorB1S2VoltageV
            | Self::O2SensorB2S1VoltageV
            | Self::O2SensorB2S2VoltageV => {
                let Some(&a) = data.first() else {
                    return Err(ObdError::Protocol(
                        "narrowband O2 voltage PID requires at least 1 data byte".to_owned(),
                    ));
                };
                Ok(f64::from(a) / 200.0)
            }
            Self::WidebandO2B1S1LambdaVoltage
            | Self::WidebandO2B2S1LambdaVoltage
            | Self::WidebandO2B1S1LambdaCurrent
            | Self::WidebandO2B2S1LambdaCurrent
            | Self::CommandedLambda => {
                if data.len() < 2 {
                    return Err(ObdError::Protocol(
                        "lambda equivalence ratio PID requires at least 2 data bytes".to_owned(),
                    ));
                }
                let raw = u16::from_be_bytes([data[0], data[1]]);
                Ok(f64::from(raw) * 2.0 / 65_536.0)
            }
            Self::CatalystTempB1S1C | Self::CatalystTempB2S1C | Self::CatalystTempB1S2C => {
                if data.len() < 2 {
                    return Err(ObdError::Protocol(
                        "catalyst temperature PID requires 2 data bytes".to_owned(),
                    ));
                }
                let raw = u16::from_be_bytes([data[0], data[1]]);
                Ok(f64::from(raw) / 10.0 - 40.0)
            }
            Self::AbsoluteLoadPct => {
                if data.len() < 2 {
                    return Err(ObdError::Protocol(
                        "PID 0x43 (Absolute Load) requires 2 data bytes".to_owned(),
                    ));
                }
                let raw = u16::from_be_bytes([data[0], data[1]]);
                Ok(f64::from(raw) * 100.0 / 255.0)
            }
            Self::FuelRailRelPressureKpa => {
                if data.len() < 2 {
                    return Err(ObdError::Protocol(
                        "PID 0x22 (Fuel Rail Rel Pressure) requires 2 data bytes".to_owned(),
                    ));
                }
                let raw = u16::from_be_bytes([data[0], data[1]]);
                Ok(f64::from(raw) * 0.079)
            }
            Self::EvapVaporPressurePa => {
                if data.len() < 2 {
                    return Err(ObdError::Protocol(
                        "PID 0x32 (EVAP Vapor Pressure) requires 2 data bytes".to_owned(),
                    ));
                }
                let raw = i16::from_be_bytes([data[0], data[1]]);
                Ok(f64::from(raw) / 4.0)
            }
            Self::CoolantTempC
            | Self::IntakeAirTempC
            | Self::AmbientAirTempC
            | Self::EngineOilTempC => {
                let Some(&a) = data.first() else {
                    return Err(ObdError::Protocol(
                        "temperature PID requires 1 data byte".to_owned(),
                    ));
                };
                Ok(f64::from(a) - 40.0)
            }
            Self::DriverDemandTorquePct | Self::ActualEngineTorquePct => {
                let Some(&a) = data.first() else {
                    return Err(ObdError::Protocol(
                        "torque percentage PID requires 1 data byte".to_owned(),
                    ));
                };
                Ok(f64::from(a) - 125.0)
            }
            Self::StftBank1Pct
            | Self::LtftBank1Pct
            | Self::StftBank2Pct
            | Self::LtftBank2Pct
            | Self::EgrErrorPct => {
                let Some(&a) = data.first() else {
                    return Err(ObdError::Protocol(
                        "fuel trim / EGR error PID requires 1 data byte".to_owned(),
                    ));
                };
                Ok((f64::from(a) - 128.0) * 100.0 / 128.0)
            }
            Self::FuelInjectionTimingDeg => {
                if data.len() < 2 {
                    return Err(ObdError::Protocol(
                        "PID 0x5D (Fuel Injection Timing) requires 2 data bytes".to_owned(),
                    ));
                }
                let raw = u16::from_be_bytes([data[0], data[1]]);
                Ok((f64::from(raw) - 26_880.0) / 128.0)
            }
            Self::EngineFuelRateLph => {
                if data.len() < 2 {
                    return Err(ObdError::Protocol(
                        "PID 0x5E (Engine Fuel Rate) requires 2 data bytes".to_owned(),
                    ));
                }
                let raw = u16::from_be_bytes([data[0], data[1]]);
                Ok(f64::from(raw) / 20.0)
            }
            Self::DistanceWithMilKm
            | Self::DistanceSinceClearKm
            | Self::EngineReferenceTorqueNm => {
                if data.len() < 2 {
                    return Err(ObdError::Protocol(
                        "16-bit unsigned PID requires 2 data bytes".to_owned(),
                    ));
                }
                let raw = u16::from_be_bytes([data[0], data[1]]);
                Ok(f64::from(raw))
            }
            Self::FuelRailAbsPressureKpa => {
                if data.len() < 2 {
                    return Err(ObdError::Protocol(
                        "PID 0x59 (Fuel Rail Abs Pressure) requires 2 data bytes".to_owned(),
                    ));
                }
                let raw = u16::from_be_bytes([data[0], data[1]]);
                Ok(f64::from(raw) * 10.0)
            }
            Self::FuelPressureKpa => {
                let Some(&a) = data.first() else {
                    return Err(ObdError::Protocol(
                        "PID 0x0A requires 1 data byte".to_owned(),
                    ));
                };
                Ok(f64::from(a) * 3.0)
            }
            Self::IntakeMapKpa | Self::VehicleSpeedKmh | Self::BarometricPressureKpa => {
                let Some(&a) = data.first() else {
                    return Err(ObdError::Protocol(
                        "1-byte Mode 01 PID requires 1 data byte".to_owned(),
                    ));
                };
                Ok(f64::from(a))
            }
            Self::TimingAdvanceDeg => {
                let Some(&a) = data.first() else {
                    return Err(ObdError::Protocol(
                        "PID 0x0E requires 1 data byte".to_owned(),
                    ));
                };
                Ok(f64::from(a) / 2.0 - 64.0)
            }
            Self::EngineRpm => {
                if data.len() < 2 {
                    return Err(ObdError::Protocol(
                        "PID 0x0C (RPM) requires 2 data bytes".to_owned(),
                    ));
                }
                let raw = (u16::from(data[0]) << 8) | u16::from(data[1]);
                Ok(f64::from(raw) / 4.0)
            }
            Self::MafGramsPerSec => {
                if data.len() < 2 {
                    return Err(ObdError::Protocol(
                        "PID 0x10 (MAF) requires 2 data bytes".to_owned(),
                    ));
                }
                let raw = (u16::from(data[0]) << 8) | u16::from(data[1]);
                Ok(f64::from(raw) / 100.0)
            }
            Self::RunTimeSinceStartSec => {
                if data.len() < 2 {
                    return Err(ObdError::Protocol(
                        "PID 0x1F requires 2 data bytes".to_owned(),
                    ));
                }
                let raw = (u16::from(data[0]) << 8) | u16::from(data[1]);
                Ok(f64::from(raw))
            }
            Self::FuelRailGaugePressureKpa => {
                if data.len() < 2 {
                    return Err(ObdError::Protocol(
                        "PID 0x23 requires 2 data bytes".to_owned(),
                    ));
                }
                let raw = (u16::from(data[0]) << 8) | u16::from(data[1]);
                Ok(f64::from(raw) * 10.0)
            }
            Self::ControlModuleVoltageV => {
                if data.len() < 2 {
                    return Err(ObdError::Protocol(
                        "PID 0x42 (Voltage) requires 2 data bytes".to_owned(),
                    ));
                }
                let raw = (u16::from(data[0]) << 8) | u16::from(data[1]);
                Ok(f64::from(raw) / 1000.0)
            }
        }
    }
}

/// ECU-reported Mode `01` supported PID bitmask covering PIDs `0x01..=0x80`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SupportedPidSet {
    /// Four 32-bit SAE J1979 bitmasks (`[0x00, 0x20, 0x40, 0x60]`).
    pub banks: [u32; 4],
}

impl SupportedPidSet {
    /// Builds a [`SupportedPidSet`] from raw `[0x00, 0x20, 0x40, 0x60]` bitmasks.
    #[must_use]
    pub const fn from_banks(banks: [u32; 4]) -> Self {
        Self { banks }
    }

    /// Returns `true` if the ECU advertised support for `pid_byte` (`0x01..=0x80`).
    #[must_use]
    pub const fn supports_byte(&self, pid_byte: u8) -> bool {
        if pid_byte == 0 || pid_byte > 0x80 {
            return false;
        }
        let bank_idx = ((pid_byte - 1) / 32) as usize;
        let bit_pos = 31 - ((pid_byte - 1) % 32);
        (self.banks[bank_idx] & (1_u32 << bit_pos)) != 0
    }

    /// Returns `true` if the ECU advertised support for `pid`.
    #[must_use]
    pub const fn supports(&self, pid: Mode01Pid) -> bool {
        self.supports_byte(pid.pid_byte())
    }

    /// Splits `requested` into `(supported, skipped)` preserving original order.
    #[must_use]
    pub fn filter_pids(&self, requested: &[Mode01Pid]) -> (Vec<Mode01Pid>, Vec<Mode01Pid>) {
        let mut supported = Vec::with_capacity(requested.len());
        let mut skipped = Vec::new();
        for &pid in requested {
            if self.supports(pid) {
                supported.push(pid);
            } else {
                skipped.push(pid);
            }
        }
        (supported, skipped)
    }
}

/// Queries Mode `01` supported-PID bitmasks (`0x00`, `0x20`, `0x40`, `0x60`) over `transport`.
///
/// Stops querying higher banks automatically when bit 0 of the previous bank is `0`.
///
/// # Errors
/// Returns [`ObdError`] if the initial `01 00` probe fails.
pub fn query_supported_mode01_pids<T: ObdTransport>(
    transport: &mut T,
    tx_id: u32,
    rx_id: u32,
    timeout: Duration,
) -> Result<SupportedPidSet, ObdError> {
    let mut banks = [0_u32; 4];
    for (idx, bank_pid) in [0x00_u8, 0x20, 0x40, 0x60].into_iter().enumerate() {
        let resp = match transport.request_payload(tx_id, rx_id, &[0x01, bank_pid], timeout) {
            Ok(r) => r,
            Err(err) if idx == 0 => return Err(err),
            Err(_) => break,
        };
        if resp.len() < 6 || resp[0] != 0x41 || resp[1] != bank_pid {
            if idx == 0 {
                return Err(ObdError::Protocol(format!(
                    "unexpected Mode 01 supported-PID response for 0x{bank_pid:02X}: {resp:02X?}"
                )));
            }
            break;
        }
        let mask = u32::from_be_bytes([resp[2], resp[3], resp[4], resp[5]]);
        banks[idx] = mask;
        // Bit 0 indicates whether the next 32-PID bank is supported.
        if (mask & 1) == 0 {
            break;
        }
    }
    Ok(SupportedPidSet::from_banks(banks))
}

/// Queries a Mode `02` freeze-frame PID (`02 <pid> <frame_number>`) over any [`ObdTransport`].
///
/// # Errors
/// Returns [`ObdError`] on timeout, negative response, or malformed payload.
pub fn query_mode02_pid<T: ObdTransport>(
    transport: &mut T,
    tx_id: u32,
    rx_id: u32,
    pid: Mode01Pid,
    frame_number: u8,
    timeout: Duration,
) -> Result<f64, ObdError> {
    let pid_byte = pid.pid_byte();
    let resp = transport.request_payload(tx_id, rx_id, &[0x02, pid_byte, frame_number], timeout)?;
    if resp.len() < 3 || resp[0] != 0x42 || resp[1] != pid_byte {
        return Err(ObdError::Protocol(format!(
            "unexpected Mode 02 PID 0x{pid_byte:02X} freeze-frame response header"
        )));
    }
    pid.decode(&resp[3..])
}

/// Queries a single Mode 01 PID over any [`ObdTransport`].
///
/// # Errors
/// Returns [`ObdError`] on timeout, negative response, or malformed payload.
pub fn query_mode01_pid<T: ObdTransport>(
    transport: &mut T,
    tx_id: u32,
    rx_id: u32,
    pid: Mode01Pid,
    timeout: Duration,
) -> Result<f64, ObdError> {
    let pid_byte = pid.pid_byte();
    let resp = transport.request_payload(tx_id, rx_id, &[0x01, pid_byte], timeout)?;
    if resp.len() < 2 || resp[0] != 0x41 || resp[1] != pid_byte {
        return Err(ObdError::Protocol(format!(
            "unexpected Mode 01 PID 0x{pid_byte:02X} response header"
        )));
    }
    pid.decode(&resp[2..])
}

/// Queries Mode 09 PID 02 (Vehicle Identification Number) and returns it redacted by default.
///
/// # Errors
/// Returns [`ObdError`] on timeout or malformed response.
pub fn query_mode09_vin<T: ObdTransport>(
    transport: &mut T,
    tx_id: u32,
    rx_id: u32,
    timeout: Duration,
) -> Result<RedactedVin, ObdError> {
    let resp = transport.request_payload(tx_id, rx_id, &[0x09, 0x02], timeout)?;
    if resp.len() < 4 || resp[0] != 0x49 || resp[1] != 0x02 {
        return Err(ObdError::Protocol(
            "unexpected Mode 09 PID 02 response header".to_owned(),
        ));
    }
    // Standard CAN Mode 09 PID 02 includes a 1-byte message count (0x01) before the 17 ASCII bytes.
    let ascii_bytes = if resp.len() >= 20 && resp[2] <= 0x05 {
        &resp[3..]
    } else {
        &resp[2..]
    };
    let raw = String::from_utf8_lossy(ascii_bytes);
    Ok(RedactedVin::from_raw(&raw))
}

/// Queries Mode 09 PID 02 (VIN), computes its keyed HMAC-SHA256 fingerprint plus
/// offline WMI/year metadata, and drops the raw VIN immediately without returning it.
///
/// # Errors
/// Returns [`ObdError`] on timeout, malformed Mode 09 response, or invalid VIN.
pub fn query_mode09_vin_fingerprint<T: ObdTransport>(
    transport: &mut T,
    tx_id: u32,
    rx_id: u32,
    hmac_key: &[u8],
    timeout: Duration,
) -> Result<(String, veda_core::vin::DecodedVin), ObdError> {
    let resp = transport.request_payload(tx_id, rx_id, &[0x09, 0x02], timeout)?;
    if resp.len() < 4 || resp[0] != 0x49 || resp[1] != 0x02 {
        return Err(ObdError::Protocol(
            "unexpected Mode 09 PID 02 response header".to_owned(),
        ));
    }
    let ascii_bytes = if resp.len() >= 20 && resp[2] <= 0x05 {
        &resp[3..]
    } else {
        &resp[2..]
    };
    let clean: String = ascii_bytes
        .iter()
        .filter(|b| b.is_ascii_alphanumeric())
        .map(|b| char::from(b.to_ascii_uppercase()))
        .collect();
    let decoded = veda_core::vin::decode_vin(&clean)
        .ok_or_else(|| ObdError::Protocol("ECU returned an invalid Mode 09 VIN".to_owned()))?;
    let fingerprint = veda_core::vin::vin_fingerprint(hmac_key, &clean);
    Ok((fingerprint, decoded))
}

/// Queries a UDS Mode `0x22` (`ReadDataByIdentifier`) DID and returns the raw data payload.
///
/// # Errors
/// Returns [`ObdError`] on timeout, UDS negative response (`0x7F`), or unexpected header.
pub fn read_uds_did<T: ObdTransport>(
    transport: &mut T,
    tx_id: u32,
    rx_id: u32,
    did: u16,
    timeout: Duration,
) -> Result<Vec<u8>, ObdError> {
    let [hi, lo] = did.to_be_bytes();
    let resp = transport.request_payload(tx_id, rx_id, &[0x22, hi, lo], timeout)?;
    if resp.len() >= 3 && resp[0] == 0x7F && resp[1] == 0x22 {
        return Err(ObdError::Protocol(format!(
            "UDS 0x22 negative response NRC 0x{:02X} for DID 0x{did:04X}",
            resp[2]
        )));
    }
    if resp.len() < 3 || resp[0] != 0x62 || resp[1] != hi || resp[2] != lo {
        return Err(ObdError::Protocol(format!(
            "unexpected UDS 0x22 response header for DID 0x{did:04X}"
        )));
    }
    Ok(resp[3..].to_vec())
}

/// Safe summary returned by a live vehicle sanity check (no raw VINs or secrets).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveSanityCheckResult {
    /// CAN bus profile used during the check.
    pub bus: CanBus,
    /// Decoded engine speed in RPM, if supported by the vehicle.
    pub rpm: Option<f64>,
    /// Decoded control module voltage in volts, if supported by the vehicle.
    pub voltage_v: Option<f64>,
    /// Decoded engine coolant temperature in degrees Celsius, if supported.
    pub coolant_c: Option<f64>,
    /// Masked VIN (`1FMCU0GX0DU******`) if Mode 09 PID 02 succeeded.
    pub masked_vin: Option<String>,
}

/// Runs a standard live sanity check (RPM, battery voltage, coolant temp, and masked VIN).
///
/// # Errors
/// Returns [`ObdError`] if every live probe fails (indicating no ECU communication).
pub fn run_live_sanity_check<T: ObdTransport>(
    transport: &mut T,
    bus: CanBus,
    timeout: Duration,
) -> Result<LiveSanityCheckResult, ObdError> {
    let rpm = query_mode01_pid(
        transport,
        PCM_PHYSICAL_TX_ID,
        PCM_PHYSICAL_RX_ID,
        Mode01Pid::EngineRpm,
        timeout,
    )
    .ok();
    let voltage_v = query_mode01_pid(
        transport,
        PCM_PHYSICAL_TX_ID,
        PCM_PHYSICAL_RX_ID,
        Mode01Pid::ControlModuleVoltageV,
        timeout,
    )
    .ok();
    let coolant_c = query_mode01_pid(
        transport,
        PCM_PHYSICAL_TX_ID,
        PCM_PHYSICAL_RX_ID,
        Mode01Pid::CoolantTempC,
        timeout,
    )
    .ok();
    let masked_vin = query_mode09_vin(transport, PCM_PHYSICAL_TX_ID, PCM_PHYSICAL_RX_ID, timeout)
        .ok()
        .map(|v| v.as_masked().to_owned());

    if rpm.is_none() && voltage_v.is_none() && coolant_c.is_none() && masked_vin.is_none() {
        return Err(ObdError::Timeout {
            operation: "live ECU sanity check (verify ignition is ON and bus matches vehicle)",
        });
    }

    Ok(LiveSanityCheckResult {
        bus,
        rpm,
        voltage_v,
        coolant_c,
        masked_vin,
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{Mode01Pid, RedactedVin, query_mode01_pid, query_mode09_vin, read_uds_did};
    use crate::isotp::IsoTpChannel;
    use crate::transport::{CanFrame, MockCanTransport};

    #[test]
    fn decodes_mode01_pids_accurately() {
        assert_eq!(Mode01Pid::CoolantTempC.decode(&[130]).ok(), Some(90.0));
        assert_eq!(Mode01Pid::IntakeMapKpa.decode(&[101]).ok(), Some(101.0));
        assert_eq!(Mode01Pid::EngineRpm.decode(&[0x0B, 0xB8]).ok(), Some(750.0));
        assert_eq!(Mode01Pid::VehicleSpeedKmh.decode(&[88]).ok(), Some(88.0));
        assert_eq!(Mode01Pid::IntakeAirTempC.decode(&[65]).ok(), Some(25.0));
        let throttle = Mode01Pid::ThrottlePositionPct.decode(&[255]).ok();
        assert_eq!(throttle, Some(100.0));
        assert_eq!(
            Mode01Pid::ControlModuleVoltageV.decode(&[0x36, 0xB0]).ok(),
            Some(14.0)
        );
    }

    #[test]
    fn redacts_vin_in_display_and_debug() {
        let vin = RedactedVin::from_raw("1FA6P8CF0H5000001");
        assert_eq!(vin.as_masked(), "1FA6P8CF0H5******");
        assert!(!format!("{vin}").contains("000001"));
        assert!(!format!("{vin:?}").contains("000001"));
    }

    #[test]
    fn queries_mode01_mode09_and_uds_mode22_over_isotp() {
        let mut mock = MockCanTransport::new();
        // Mode 01 RPM = 800.0 (0x0C80)
        mock.push_rx_batch(vec![CanFrame::new(
            0x7E8,
            &[0x04, 0x41, 0x0C, 0x0C, 0x80, 0x00, 0x00, 0x00],
        )]);
        // Mode 09 VIN multi-frame
        mock.push_rx_batch(vec![CanFrame::new(
            0x7E8,
            &[0x10, 0x14, 0x49, 0x02, 0x01, b'1', b'F', b'A'],
        )]);
        mock.push_rx_batch(vec![
            CanFrame::new(0x7E8, &[0x21, b'6', b'P', b'8', b'C', b'F', b'0', b'H']),
            CanFrame::new(0x7E8, &[0x22, b'5', b'1', b'2', b'3', b'4', b'5', b'6']),
        ]);
        // UDS 22 F4 0C -> 62 F4 0C 0C 80
        mock.push_rx_batch(vec![CanFrame::new(
            0x7E8,
            &[0x05, 0x62, 0xF4, 0x0C, 0x0C, 0x80, 0x00, 0x00],
        )]);

        let mut ch = IsoTpChannel::new(mock).with_poll_interval(Duration::from_millis(1));
        let rpm = query_mode01_pid(
            &mut ch,
            0x7E0,
            0x7E8,
            Mode01Pid::EngineRpm,
            Duration::from_millis(50),
        )
        .ok();
        assert_eq!(rpm, Some(800.0));

        let vin = query_mode09_vin(&mut ch, 0x7E0, 0x7E8, Duration::from_millis(50)).ok();
        assert_eq!(
            vin.as_ref().map(RedactedVin::as_masked),
            Some("1FA6P8CF0H5******")
        );

        let did = read_uds_did(&mut ch, 0x7E0, 0x7E8, 0xF40C, Duration::from_millis(50)).ok();
        assert_eq!(did, Some(vec![0x0C, 0x80]));
    }
}
