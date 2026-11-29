+++
title = "Invalid request"
description = "The request is malformed or asks for something the daemon cannot do — for example a body that is not the documented JSON, a clock move backwards, or a day the sandbox does not replay."
[extra]
status = 400
+++

The request is malformed or asks for something the daemon cannot do — for example a body that is not the documented JSON, a clock move backwards, or a day the sandbox does not replay.

## What to do

Read `detail`: it names what to change. The [API](@/api.md) lists every request shape.
