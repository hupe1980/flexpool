+++
title = "Conflicts with the current state"
description = "The request is valid, but the current state does not allow it: trading is halted, the day-ahead gate has passed, or a pre-trade check failed. The detail says which."
[extra]
status = 409
+++

The request is valid, but the current state does not allow it: trading is halted, the day-ahead gate
has passed, or a pre-trade check failed. The `detail` names which.

## What to do

- **Halted** — someone pressed the kill switch; *Buch* shows who and why. Resume with a reason once the
  cause is resolved, then release again.
- **Gate passed** — the auction for that day is closed; nothing can be released for it any more.
- **Check failed** — the failing check and its numbers are in the detail and in *Buch*. Choose a more
  cautious plan or ask whoever owns the limits (`book.max_order_mw`, `book.max_day_buy_eur`).
- **Not halted** — resume was sent while trading runs.
