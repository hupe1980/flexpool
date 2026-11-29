+++
title = "Unauthorized"
description = "The request came from outside the trusted networks and carried no valid bearer token or proxy identity."
[extra]
status = 401
+++

The request came from outside `auth.trusted_networks` and carried neither a bearer token whose
SHA-256 is listed in `auth.token_hashes` nor the identity header named by `auth.proxy_user_header`.
The answer carries `WWW-Authenticate: Bearer realm="flexpool"`. `/healthz` never asks for this.

## What to do

Ask the operator for a token and send it as `Authorization: Bearer <token>`. Operators issue one
with `flexpool token new`, which prints the token once and the hash to put into the configuration.
