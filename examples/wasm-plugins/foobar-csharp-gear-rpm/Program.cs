using System.Globalization;
using FooBarGearRpm;

// Zero-unsafe C# WASI plugin calculating road speed from RPM, gear ratio,
// final drive ratio, and tire diameter in inches.
VedaPanel.Run(req =>
{
    var rpm = Math.Clamp(req.DoubleVal("rpm", 3000.0), 500.0, 12000.0);
    var gear = Math.Clamp(req.DoubleVal("gear", 1.0), 0.4, 6.0);
    var finalDrive = Math.Clamp(req.DoubleVal("final_drive", 4.10), 2.0, 6.5);
    var tireInches = Math.Clamp(req.DoubleVal("tire_in", 25.0), 18.0, 40.0);

    // Speed (MPH) = (RPM * TireDiameter * pi) / (Gear * FinalDrive * 1056)
    var mph = (rpm * tireInches * Math.PI) / (gear * finalDrive * 1056.0);
    var kph = mph * 1.609344;

    return VedaPanel.New("Gear Speed Estimator")
        .Subtitle("Drivetrain speed from RPM, gear ratio, final drive, and tire size (zero-unsafe C# WASI)")
        .Stat("Road Speed (MPH)", $"{mph.ToString("F1", CultureInfo.InvariantCulture)} mph", "accent")
        .Stat("Road Speed (KM/H)", $"{kph.ToString("F1", CultureInfo.InvariantCulture)} km/h", "success")
        .Divider()
        .NumberInput("rpm", "Engine Speed", rpm, 500, 12000, 100, "RPM")
        .NumberInput("gear", "Gear Ratio", gear, 0.4, 6.0, 0.01)
        .NumberInput("final_drive", "Final Drive Ratio", finalDrive, 2.0, 6.5, 0.05)
        .NumberInput("tire_in", "Tire Diameter", tireInches, 18.0, 40.0, 0.1, "in")
        .Button("calculate", "Calculate Speed");
});
