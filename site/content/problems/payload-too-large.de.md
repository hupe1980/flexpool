+++
title = "Nutzlast zu groß"
description = "Der Request-Body überschreitet `http.body_limit_bytes` (Voreinstellung 1 MiB)."
[extra]
status = 413
+++

Der Request-Body überschreitet `http.body_limit_bytes` (Voreinstellung 1 MiB).

## Was tun

Einen kleineren Body senden. Betreiber können die Grenze bis 64 MiB anheben; große Bodies deuten meist auf den falschen Endpunkt hin.
