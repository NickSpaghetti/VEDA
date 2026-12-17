package main

import (
	"encoding/json"
	"io"
	"os"
	"strconv"
	"strings"
)

// HookRequest is the outer WASI stdin JSON envelope sent by VEDA.
type HookRequest struct {
	Hook  string       `json:"hook"`
	Input PanelRequest `json:"input"`
}

// PanelRequest carries submitted form values and verified state.
type PanelRequest struct {
	PanelID  string            `json:"panel_id,omitempty"`
	PageSlug string            `json:"page_slug,omitempty"`
	ActionID string            `json:"action_id,omitempty"`
	Values   map[string]string `json:"values,omitempty"`
}

func (r PanelRequest) Float64(key string, fallback float64) float64 {
	raw, ok := r.Values[key]
	if !ok {
		return fallback
	}
	v, err := strconv.ParseFloat(strings.TrimSpace(raw), 64)
	if err != nil {
		return fallback
	}
	return v
}

// Panel mirrors veda-plugin-sdk's schema v1 fluent UI builder with zero unsafe code.
type Panel struct {
	SchemaVersion int              `json:"schema_version"`
	Title         string           `json:"title"`
	SubtitleText  string           `json:"subtitle,omitempty"`
	Blocks        []map[string]any `json:"blocks"`
}

func NewPanel(title string) *Panel {
	return &Panel{SchemaVersion: 1, Title: title, Blocks: make([]map[string]any, 0, 8)}
}

func (p *Panel) Subtitle(text string) *Panel {
	p.SubtitleText = text
	return p
}

func (p *Panel) Stat(label, value, tone string) *Panel {
	p.Blocks = append(p.Blocks, map[string]any{"kind": "stat", "label": label, "value": value, "tone": tone})
	return p
}

func (p *Panel) Text(text string) *Panel {
	p.Blocks = append(p.Blocks, map[string]any{"kind": "text", "text": text})
	return p
}

func (p *Panel) Callout(title, text, tone string) *Panel {
	p.Blocks = append(p.Blocks, map[string]any{"kind": "callout", "title": title, "text": text, "tone": tone})
	return p
}

func (p *Panel) Divider() *Panel {
	p.Blocks = append(p.Blocks, map[string]any{"kind": "divider"})
	return p
}

func (p *Panel) NumberInput(name, label string, value, min, max, step float64, unit string) *Panel {
	p.Blocks = append(p.Blocks, map[string]any{
		"kind":  "number_input",
		"name":  name,
		"label": label,
		"value": strconv.FormatFloat(value, 'f', -1, 64),
		"min":   strconv.FormatFloat(min, 'f', -1, 64),
		"max":   strconv.FormatFloat(max, 'f', -1, 64),
		"step":  strconv.FormatFloat(step, 'f', -1, 64),
		"unit":  unit,
	})
	return p
}

func (p *Panel) Button(actionID, label string) *Panel {
	p.Blocks = append(p.Blocks, map[string]any{"kind": "button", "action_id": actionID, "label": label, "tone": "accent"})
	return p
}

func RunPanelPlugin(handler func(PanelRequest) *Panel) {
	raw, _ := io.ReadAll(os.Stdin)
	var env HookRequest
	_ = json.Unmarshal(raw, &env)
	panel := handler(env.Input)
	out, err := json.Marshal(panel)
	if err == nil {
		_, _ = os.Stdout.Write(out)
	}
}
