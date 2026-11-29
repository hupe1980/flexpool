# Provenance

Files copied from the mako desk (github.com/hupe1980/mako, `desk/`). `npm run drift` compares each copy
with the sibling checkout when it exists and reports any difference.

| Copy                         | Origin                       | mako commit                                |
| ---------------------------- | ---------------------------- | ------------------------------------------ |
| `src/design/mako-tokens.css` | `desk/src/design/tokens.css` | `129b9e6b2676251c27fe963d2a13640b86ec767b` |

Conventions adopted (not copied as files): the token-only colour rule, one accent, status as tinted text with
icon and word, `light-dark()` pairs with system/light/dark, prefers-contrast and reduced-motion handling,
de-first typed catalogues, the UI computes nothing that decides.

flexpool's own additions live in `src/design/tokens.css`: alarm priorities P1–P3, data quality, modes, and a
muted data palette for chart series.
