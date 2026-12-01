+++
title = "Überlastet"
description = "Der Dienst kann das gerade nicht annehmen: zu viele Requests gleichzeitig, oder, mit `detail`, ein Ereignis, das er nicht festhalten oder einreihen konnte."
[extra]
status = 503
+++

Ohne `detail`: mehr als `http.max_in_flight` Requests (Voreinstellung 256) waren gleichzeitig in
Bearbeitung. Der Dienst antwortet sofort statt zu warten. Mit Backoff wiederholen (1 s, 2 s, 4 s);
dauerhafte Überlast heißt, ein Client pollt zu schnell.

Mit `detail`: der [Markt-Versand](@/flexibility.de.md#zugestellt-wie-festgehalten) hat ein Ereignis
abgelehnt — 1.000 Zustellungen warten, oder Journal oder Spool sind nicht beschreibbar (das Log nennt
die Ursache). Nichts wurde festgehalten oder gesendet. Erst die fehlgeschlagenen Zustellungen oder den
Speicher klären, dann erneut senden.
