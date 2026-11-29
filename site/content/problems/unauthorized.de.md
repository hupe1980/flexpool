+++
title = "Nicht angemeldet"
description = "Die Anfrage kam von außerhalb der vertrauenswürdigen Netze und trug weder ein gültiges Bearer-Token noch eine Proxy-Identität."
[extra]
status = 401
+++

Die Anfrage kam von außerhalb von `auth.trusted_networks` und trug weder ein Bearer-Token, dessen
SHA-256 in `auth.token_hashes` steht, noch den in `auth.proxy_user_header` benannten
Identitäts-Header. Die Antwort trägt `WWW-Authenticate: Bearer realm="flexpool"`. `/healthz` fragt
nie danach.

## Was tun

Beim Betrieb ein Token erfragen und als `Authorization: Bearer <token>` mitsenden. Der Betrieb
erzeugt es mit `flexpool token new`; das Token wird einmal angezeigt, dazu der Hash für die
Konfiguration.
