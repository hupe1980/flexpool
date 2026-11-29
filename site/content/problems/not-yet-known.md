+++
title = "Not yet known"
description = "The data asked for is not known yet at the current instant — for example day-ahead prices before their publication. flexpool never answers with data from the future."
[extra]
status = 425
+++

The data asked for is not known yet at the current instant — for example day-ahead prices before their publication. flexpool never answers with data from the future.

## What to do

Wait until the time named in `detail`, or in the sandbox advance the test clock: `POST /api/v1/sandbox/clock/advance` with `{"to":"next-gate"}`.
