+++
title = "Service overloaded"
description = "The daemon cannot take this now: too many requests in flight, or, with a `detail`, an event it could not record or queue."
[extra]
status = 503
+++

Without `detail`: more than `http.max_in_flight` requests (default 256) were in flight. The daemon
answers at once instead of queueing. Retry with backoff (1 s, 2 s, 4 s); persistent overload means a
client polls too fast.

With `detail`: the [market outbox](@/flexibility.md#delivered-exactly-as-recorded) refused an event —
1,000 deliveries wait, or the journal or its spool cannot be written (the log names the cause).
Nothing was recorded or sent. Resolve the failed deliveries, or the storage, then send again.
