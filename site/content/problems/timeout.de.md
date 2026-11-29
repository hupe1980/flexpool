+++
title = "Zeitüberschreitung"
description = "Der Request dauerte länger als `http.request_timeout_secs` (Voreinstellung 30 s) und wurde abgebrochen."
[extra]
status = 408
+++

Der Request dauerte länger als `http.request_timeout_secs` (Voreinstellung 30 s) und wurde abgebrochen.

## Was tun

Einmal wiederholen. Tritt es erneut auf, die `request_id` im Log des Dienstes nachschlagen.
