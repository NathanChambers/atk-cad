# External solver examples

## FSAE rear suspension

The fixture uses the rear-end concept's mounting points and simplified rigid geometry. The solver reads the saved CAD snapshot and solves four wishbone leg lengths, the toe link length, and prescribed vertical wheel travel for each active corner. The body and rod of each damper are separate rigid leaves. The script requires Python 3 and the checkout-built ATK-CAD CLI.

Run from the toolkit root in PowerShell.

```powershell
$cad = (Resolve-Path 'atk-cad/target/release/atk-cad-cli.exe').Path
$fixture = Join-Path $env:TEMP ('atk-cad-fsae-motion-' + [guid]::NewGuid())
python atk-cad/tests/fixtures/kinematics/fsae_bump.py --cad $cad --project $fixture --output "$fixture/run.json"
```

The CAD assembly session is `fsae-rear`. The output follows the [kinematics result contract](../../../docs/kinematics-results.md). The script uses a separate native assembly session for each scoped clearance calculation and checks that the result references the original assembly revision.

Use `--regime all` to write `run.json`, `run-heave.json`, and `run-roll.json` from the same CAD revision. Pass `--regime heave` or `--regime roll` to write just that case at the requested output path.

The upper inboard wishbone pickups default to Z = 318 mm. The inboard toe-link pickup defaults to Z = 213.21 mm on both sides, with the fore-aft and lateral coordinates held fixed. Pass `--upper-inner-height 315 --toe-inner-height 212.05` to reproduce the prior toe-tuned geometry. Use `--toe-inner-height 200` with that upper height to reproduce the original geometry. Compare toe and camber at equal rear heave as a rear-axle proxy for pitch-induced changes.

| Regime | Left wheel input | Right wheel input |
| --- | --- | --- |
| Bump and droop | −40 mm to +40 mm | Fixed at nominal |
| Heave | −40 mm to +40 mm | Equal to left |
| Roll | −40 mm to +40 mm | Opposite to left |

Positive toe means toe-in. Positive camber tilts the top of the measured wheel outward. Positive damper travel means compression from nominal. Fit diagnostics measure the separation of the damper attachment centers from the corresponding bracket centers for the idealized fixture joints. Clearance covers the damper against the upper arms, tyre, and frame rails. Intentional joints and unrelated component pairs are outside that scope.

For heave and roll, the solver projects each wishbone's inner pickup midpoint and outer ball joint into the rear YZ plane. The upper and lower projected arm lines intersect at that side's instant center. The contact point is the lowest point on a rigid tyre circle in the solved wheel plane. The left and right lines from contact points to instant centers intersect at the rear geometric roll center. Reported Y and Z are relative to the nominal assembly coordinates. The crossing-sine metric is the smallest absolute sine of the three crossing angles. Values near zero identify sensitive intersections. A projected crossing at or below `1e-9` leaves roll-center Y and Z blank and hides the roll-center overlay while retaining the solved pose and other measurements. Finite intersections far outside the track can arise from near-parallel lines and do not predict vehicle handling.

Roll playback places both rigid rear tyre envelopes on Z = 0 by rotating and translating the solved assembly as a whole. The contact overlays mark the lowest point on each tyre envelope. Chassis roll is relative to this plane, and toe, camber and geometric roll-center coordinates are chassis-relative. Heave and single-wheel bump keep the chassis fixed for comparison.

The case assumptions can be changed with `--mass`, `--wheelbase`, `--cg-forward`, and `--cg-height`. The CG point and front axle line show those references. Prescribed wheel travel solves rear geometry without tyre deformation, load transfer, front suspension behavior, or force balance.
