package main

import "fmt"

// Zero-unsafe Go WASI plugin calculating four-stroke Injector Duty Cycle (IDC)
// from RPM and injector pulsewidth in milliseconds.
func main() {
	RunPanelPlugin(func(req PanelRequest) *Panel {
		rpm := req.Float64("rpm", 6500)
		if rpm < 500 {
			rpm = 500
		} else if rpm > 12000 {
			rpm = 12000
		}
		pwMs := req.Float64("pw_ms", 14.5)
		if pwMs < 0.5 {
			pwMs = 0.5
		} else if pwMs > 40 {
			pwMs = 40
		}

		// Four-stroke cycle duration = 120,000 ms / RPM
		cycleMs := 120000.0 / rpm
		idcPct := (pwMs / cycleMs) * 100.0

		tone := "success"
		statusTitle := "Headroom Healthy"
		statusMsg := "Injector duty cycle is below the 80% continuous safety threshold."
		if idcPct >= 90.0 {
			tone = "danger"
			statusTitle = "Injector Static Risk"
			statusMsg = "Duty cycle is above 90%. Larger injectors or higher base fuel pressure are recommended."
		} else if idcPct >= 80.0 {
			tone = "warning"
			statusTitle = "Approaching Limit"
			statusMsg = "Duty cycle is between 80% and 90%. Monitor wideband lambda closely at high RPM."
		}

		return NewPanel("Injector Duty Cycle").
			Subtitle("Four-stroke fuel injector headroom estimator (zero-unsafe Go WASI)").
			Stat("Duty Cycle", fmt.Sprintf("%.1f%%", idcPct), tone).
			Stat("Available Window", fmt.Sprintf("%.2f ms", cycleMs), "accent").
			Callout(statusTitle, statusMsg, tone).
			Divider().
			NumberInput("rpm", "Engine Speed", rpm, 500, 12000, 100, "RPM").
			NumberInput("pw_ms", "Injector Pulsewidth", pwMs, 0.5, 40, 0.1, "ms").
			Button("calculate", "Calculate Duty Cycle")
	})
}
