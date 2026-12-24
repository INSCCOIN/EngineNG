# EngineNG

Build a drivetrain on a canvas, then get it as a BeamNG.drive mod that you can
select in any car.

**Status: early.** The canvas, simulator and generator are tested, including
against real community mods. Nothing has been confirmed inside the game yet.
See [docs/in-game-checks.md](docs/in-game-checks.md).

## What it does

- **Canvas.** Drag engine, clutch or torque converter, gearbox, transfer case
  and differentials onto a car seen from above, and wire them to the wheels.
  Impossible connections are refused with a reason. Start from FWD, RWD, AWD,
  4x4, mid-engine or rear-engine layouts.
- **Your parts and the game's.** The shelf lists every engine and gearbox in
  your installed cars and mods. Drop one on a block to swap it.
- **Engine bench.** Design an engine from bore and stroke up, with a
  crank-angle simulation and live dyno sheet.
- **Make mod for every car.** Generates the drivetrain for each installed car,
  plus a ready-made `[NG]` configuration in the vehicle selector. It writes one
  mod, `mods/unpacked/engineng`; deleting that folder undoes everything.
- **Try in my car.** Fits it to the car you are driving and respawns it.

Not built yet: low range, hybrids and electric motors, more than one engine or
three axles, new engine visuals, generated sounds.

## Run it

Windows builds are attached to each run of the `build` workflow. From source:

    cargo run --release -p engineng

The app looks for your game and user folders itself; Setup lets you choose
them. After the first build, restart the game once so it loads the new mod.

## How one design fits every car

A car's drivetrain parts mix performance data with mounts, nodes and meshes
that fit only that car. For each car, EngineNG loads its default setup, copies
the parts that hold its drivetrain, removes their powertrain devices while
keeping their structure, and puts the new drivetrain in the engine part. So the
new drivetrain works like yours but looks like the original.

Some cars keep axles outside the engine's slot. Those need several parts
changed together, which the `[NG]` configuration and "Try in my car" both do.
Cars with no combustion engine, and hybrids, are skipped with a reason.

## Known limits

- A designed engine's boost is baked into its torque curve, so there is no
  turbo lag, boost gauge or turbo sound. Swapped engines keep their real turbo.
- Intake tuning is a correlation, and exhaust wave tuning is not modelled, so
  very high-revving engines read low.
- A newly driven axle has no visible halfshafts, and the original shifter stays.
- Generated parts contain copies of the recipient car's part data. Fine for
  your own use; do not upload a built mod without permission from the authors.

## Layout

| Path | Contents |
| --- | --- |
| `crates/core` | Parser, scanner, simulator, drivetrain graph, every-car generator, mod writer |
| `crates/app` | Desktop UI (egui) |
| `mod` | In-game Lua, embedded into the app |

    cargo test --workspace
    cargo run -p engineng-core --example sim               # reference dyno sheets
    cargo run -p engineng-core --example corpus -- DIR...  # stress test on unpacked mods
