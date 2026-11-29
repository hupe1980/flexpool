+++
title = "Service overloaded"
description = "More than `http.max_in_flight` requests (default 256) were in flight. The daemon answers immediately instead of queueing, so it stays responsive."
[extra]
status = 503
+++

More than `http.max_in_flight` requests (default 256) were in flight. The daemon answers immediately instead of queueing, so it stays responsive.

## What to do

Retry with backoff (for example 1 s, 2 s, 4 s). Persistent overload means a client is polling too fast — use the event stream instead of polling.
