+++
title = "Überlastet"
description = "Mehr als `http.max_in_flight` Requests (Voreinstellung 256) waren gleichzeitig in Bearbeitung. Der Dienst antwortet sofort statt zu warten und bleibt so ansprechbar."
[extra]
status = 503
+++

Mehr als `http.max_in_flight` Requests (Voreinstellung 256) waren gleichzeitig in Bearbeitung. Der Dienst antwortet sofort statt zu warten und bleibt so ansprechbar.

## Was tun

Mit Backoff wiederholen (etwa 1 s, 2 s, 4 s). Dauerhafte Überlast bedeutet, dass ein Client zu schnell pollt.
