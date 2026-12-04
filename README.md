# Power applet for the COSMIC desktop

A COSMIC panel applet for laptop power: charge level and watts in the panel, and a popup with battery details. Forked from [AceMythos/cosmic-power-monitor](https://github.com/AceMythos/cosmic-power-monitor), and being reworked toward an Omarchy-style popup with a charge limit and power-profile switching.

## What it does

- Panel shows a theme-aware battery glyph and watts: `-12.7W(2h 10m)` discharging, `+26.5W(1h 36m)` charging, `✓ Full` when fully charged
- Popup shows percentage, status, charge or discharge rate, capacity, health, cycle count and time remaining

## Build and install

```bash
# System deps (once)
sudo apt install libxkbcommon-dev libfontconfig-dev libfreetype-dev libexpat1-dev cmake pkgconf just

just            # release build
just test       # unit tests
just install    # per-user install under ~/.local, no sudo
just uninstall
```

Then add **Power** to your panel via COSMIC Settings -> Desktop -> Panel -> Add applet.

## How the reading works

The applet reads `power_now` from the kernel power-supply interface in `/sys/class/power_supply/`. It aggregates every **system** battery the kernel reports as `type=Battery` that exposes a battery reading (`capacity`, `energy_now`, or `charge_now`), summing their energy and power. Peripheral batteries (stylus, headset, gamepad) are skipped: drivers mark them with `scope=Device` or name them `hid-<id>-battery-<n>`, and counting a 0% peripheral would drag the panel reading down. If a machine reports only peripheral batteries, the applet falls back to those instead of reporting nothing. If `power_now` is unavailable, it derives watts from `current_now * voltage_now`.

The number is battery charge/discharge power, not total system draw. The label shows `—` when no rate is available, `✓ Full` when fully charged, and `Stopped` when the battery reports no power while charging or not charging. The applet polls every 250ms.

## Debugging / Logs

The applet logs to stderr using the `log` crate. Under COSMIC, stderr lands in the user journal:

```bash
# Live log stream (INFO and above)
journalctl --user -f | grep -i power
```

When running from source, logs appear directly in the terminal. Default level is
`info`; use `cargo build --release && RUST_LOG=debug ./target/release/cosmic-ext-applet-power`
for verbose detail (per-poll readings, battery selection) or `RUST_LOG=warn` for
errors only.

## Requirements

- Pop!_OS 24.04+ with COSMIC desktop
- Rust toolchain (for source builds): `curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh`

## License

MIT
