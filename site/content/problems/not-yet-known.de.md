+++
title = "Noch nicht bekannt"
description = "Die angefragten Daten sind zum aktuellen Zeitpunkt noch nicht bekannt — etwa Day-Ahead-Preise vor ihrer Veröffentlichung. flexpool antwortet nie mit Daten aus der Zukunft."
[extra]
status = 425
+++

Die angefragten Daten sind zum aktuellen Zeitpunkt noch nicht bekannt — etwa Day-Ahead-Preise vor ihrer Veröffentlichung. flexpool antwortet nie mit Daten aus der Zukunft.

## Was tun

Bis zum in `detail` genannten Zeitpunkt warten oder in der Sandbox die Testuhr vorstellen: `POST /api/v1/sandbox/clock/advance` mit `{"to":"next-gate"}`.
