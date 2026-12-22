# Provenance

Files copied unchanged from the Open Utility Stack's design (`open-utility-stack/design/`). Their first
line carries the stack's stamp. Biome skips them, so a copy stays the file it claims to be. `npm run drift`
fails on a copy without a stamp and reports any difference from `../open-utility-stack` (or
`FLEXPOOL_UMBRELLA`) when that checkout is present.

| Copy                   | Origin             | Stamp          |
| ---------------------- | ------------------ | -------------- |
| `src/design/stack.css` | `design/stack.css` | `31dab65b844a` |
| `src/design/Icon.tsx`  | `design/Icon.tsx`  | `31dab65b844a` |

To update: copy both files again unchanged, run `npm run check`, and update the stamps above.

flexpool's own additions live in `src/design/tokens.css` and never redefine a stack token: alarm
priorities P1–P3, data quality, modes, chart extras (band, now and gate lines), the popover's shadow and
the dialog scrim. `npm run design` (in `npm run check`) fails on a raw colour, a raw duration, an
off-ramp font size or weight, a token that is not defined, and a hard-coded `aria-label`.
