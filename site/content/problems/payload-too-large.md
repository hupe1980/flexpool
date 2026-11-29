+++
title = "Payload too large"
description = "The request body exceeds `http.body_limit_bytes` (default 1 MiB)."
[extra]
status = 413
+++

The request body exceeds `http.body_limit_bytes` (default 1 MiB).

## What to do

Send a smaller body. Operators can raise the limit up to 64 MiB, but large bodies usually mean the wrong endpoint.
