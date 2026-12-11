# 0597: A choice of tone curve, applied once after the world is drawn

Date: 2026-12-11. Status: accepted. Focuses 4 (graphics), 3 (performance), 1 (modularity).
Roadmap package REN-15.

## Context

`ToneMapping` maps light with one curve, Narkowicz's fit of ACES. It lifts mid-tones and
turns bright saturated colours toward white and yellow, which moves the colours a stylised
game chose by hand. Such a game wants a curve that keeps hue, or no curve at all. The rule
of every package: no new field on an existing resource, and a scene without the new resource
draws the same pixels.

## Options

1. Apply the chosen curve everywhere the filmic curve is applied today: the lit shader's
   last step, particles, the bloom composite and the effects pass. Four places to keep in
   step, and the lit shader would branch on it per pixel.
2. A new resource whose non-filmic curves draw the world through the floating-point target
   (as bloom, effects and depth of field already do) and apply the curve once in the
   composite or effects pass, where the curve is picked by one uniform number.

## Decision

Option 2. Resource `ToneCurve { kind }` with `ToneCurveKind` `Filmic` (the default, the
same picture as without the resource), `Neutral` (Khronos PBR Neutral: colours below about
0.76 pass with a small offset, highlights compress toward white along their own hue) and
`Off` (exposure, then a clamp). It does nothing without `ToneMapping`. The post uniform's
fourth number names the curve (0 no tone mapping, 1 filmic, 2 neutral, 3 none). The clear
and fog colours are mapped back through the chosen curve (`post::untone`; neutral by a few
Newton steps per channel) so they come out as given.

## Consequences

- A neutral or no-curve frame pays for the floating-point target and one full-screen pass
  when it had no bloom or effects already: a cost stated with bloom's.
- Neutral cannot make a bright saturated colour (it turns highlights toward white by
  design), so such a clear or fog colour comes out paler than given.
