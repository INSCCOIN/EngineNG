# In-game checks

These are assumptions about BeamNG.drive that can only be confirmed by running
it. Work through them in order; each depends on the one before.

1. **The mod loads.** Build, restart the game, open the console (`~`). There
   should be no errors mentioning `engineng`.
2. **It can be selected.** In the vehicle selector, pick a car and look for a
   configuration starting with `[NG]`. In the parts menu, the engine slot has a
   part with the same name.
3. **It runs.** The car starts, idles, shifts through every gear and drives the
   wheels you wired. Try RWD first, then turn a front-drive car into AWD: that
   tests shafts to wheels that were not driven before.
4. **Torque matches.** Compare the game's torque curve with the dyno sheet.
   EngineNG assumes the game subtracts `friction` and `dynamicFriction` from
   the torque table, and adds them back when exporting. If the game reads
   consistently high by about that much, the assumption is wrong; the place to
   change is `donor_from_design` in `crates/core/src/transplant.rs`.
5. **Torque split.** EngineNG assumes a transfer case's first output is the
   rear and that `diffTorqueSplit` is the first output's share, as in the
   game's own AWD cars. Set 100% rear and check that only the rear spins.
6. **Try in my car.** This edits `config.partsTree` and respawns, an approach
   used by other current mods. Refreshing changed files uses `jbeam/io`'s
   `onFileChanged`, which is an internal function. If changes only appear after
   a restart, that is the part to look at.
7. **A real turbo engine.** Use one from another car. Check that boost builds
   and that no second turbo is fitted.
