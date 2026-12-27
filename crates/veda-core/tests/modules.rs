#![forbid(unsafe_code)]

//! Integration tests for universal all-system vehicle ECU modules and Health Reports.

use veda_core::analysis::{ChannelSubsystem, classify_channel_subsystem};
use veda_core::modules::{
    VehicleModuleGroup, all_vehicle_modules, build_module_health_report, lookup_vehicle_module,
};
use veda_core::{FaultCode, FaultStatus, FaultSystem};

#[test]
fn universal_module_registry_resolves_all_system_ecus_and_aliases()
-> Result<(), Box<dyn std::error::Error>> {
    assert!(all_vehicle_modules().len() >= 18);

    let bcm = lookup_vehicle_module("BCMII").ok_or("BCMII alias should resolve to BCM")?;
    assert_eq!(bcm.code, "BCM");
    assert_eq!(bcm.group, VehicleModuleGroup::BodyAndComfort);

    for code in [
        "APIM", "BCMII", "IPC", "PCM", "RCM", "RGTM", "ABS", "ACM", "FCIM", "TCM", "PSCM", "HVAC",
        "GWM", "BMS",
    ] {
        assert!(
            lookup_vehicle_module(code).is_some(),
            "expected module '{code}' in universal registry"
        );
    }
    Ok(())
}

#[test]
fn multi_module_health_report_groups_abnormal_before_normal_across_all_domains()
-> Result<(), Box<dyn std::error::Error>> {
    let faults = vec![
        FaultCode::new(
            FaultSystem::Manufacturer,
            "P0234:00-EC",
            FaultStatus::Confirmed,
        )?
        .with_module("PCM"),
        FaultCode::new(
            FaultSystem::Manufacturer,
            "P0316:00-28",
            FaultStatus::Confirmed,
        )?
        .with_module("PCM"),
        FaultCode::new(
            FaultSystem::Manufacturer,
            "U0140:00-28",
            FaultStatus::Confirmed,
        )?
        .with_module("IPC"),
        FaultCode::new(
            FaultSystem::Manufacturer,
            "B1213:00-0A",
            FaultStatus::Confirmed,
        )?
        .with_module("BCMII"),
        FaultCode::new(
            FaultSystem::Manufacturer,
            "B0001:13-AF",
            FaultStatus::Confirmed,
        )?
        .with_module("RCM"),
    ];

    let report = build_module_health_report(
        &faults,
        &[
            "APIM", "BCMII", "IPC", "PCM", "RCM", "RGTM", "ABS", "ACM", "FCIM",
        ],
    );

    assert_eq!(report.len(), 9);
    // First 4 entries are the abnormal modules (BCM, IPC, PCM, RCM)
    assert!(report[..4].iter().all(|m| !m.is_normal));
    assert!(report[4..].iter().all(|m| m.is_normal));

    let pcm = report
        .iter()
        .find(|m| m.code == "PCM")
        .ok_or("PCM entry missing")?;
    assert_eq!(pcm.dtc_count, 2);
    assert_eq!(pcm.parsed_dtcs[0].status_byte, Some(0xEC));

    let abs = report
        .iter()
        .find(|m| m.code == "ABS")
        .ok_or("ABS entry missing")?;
    assert!(abs.is_normal);
    assert_eq!(abs.dtc_count, 0);
    Ok(())
}

#[test]
fn channel_subsystem_classifier_groups_all_vehicle_domains() {
    assert_eq!(
        classify_channel_subsystem("Measured Boost At Throttle Inlet Pressure Sensor(kPa)"),
        ChannelSubsystem::BoostAndTurbo
    );
    assert_eq!(
        classify_channel_subsystem("Actual Turbine Shaft Speed(rpm)"),
        ChannelSubsystem::TransmissionAndDrivetrain
    );
    assert_eq!(
        classify_channel_subsystem("Brake Pressure Applied"),
        ChannelSubsystem::BrakesAndChassis
    );
    assert_eq!(
        classify_channel_subsystem("Air Conditioning Compressor Commanded State"),
        ChannelSubsystem::BodyAndElectrical
    );
    assert_eq!(
        classify_channel_subsystem("Cylinder 1 Knock/Combustion Performance Counter"),
        ChannelSubsystem::IgnitionAndMisfire
    );
}
