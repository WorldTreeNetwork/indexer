## ADDED Requirements

### Requirement: The HTTP listener reads PROXY protocol only from a trusted peer
When `--proxy-protocol` is off, the default, the HTTP listener SHALL
pass each accepted TCP stream to HTTP untouched.

When `--proxy-protocol` is on, the listener SHALL apply the one order
in the `serve-tracker` requirement "Forwarded-for is opt-in and
addresses stay in the swarm" before it parses HTTP on that connection.
The order SHALL be the same for every route, including `GET /mesh/v1`.
A connection the order refuses SHALL be closed with no HTTP response.
A connection the order accepts SHALL serve HTTP on the bytes after the
header. The header read SHALL run on that connection's task and SHALL
NOT stall acceptance of other connections. A trusted peer that sends
no bytes SHALL be closed at the 5 second timeout and SHALL NOT hold
the accept loop for that wait.

Accept errors SHALL keep today's behaviour on both paths. A
connection-level error SHALL continue, and any other accept error
SHALL be logged and retried after 1 second. The flag-off listener
SHALL take that behaviour from axum's `TcpListener` accept. The
flag-on accept loop SHALL be a supervised task with a bounded queue
of connections accepted but not yet served. A full queue SHALL pause
accepting and SHALL NOT drop a connection already accepted. If that
loop or its queue ends while the server is not shutting down, the
HTTP task SHALL return an error and the process SHALL exit. Shutdown
SHALL NOT be that error.

#### Scenario: the flag off leaves a PROXY prefix as HTTP
- GIVEN `--proxy-protocol` is off
- WHEN a client sends a valid PROXY v1 line and then an HTTP request on the same connection
- THEN the server parses those bytes as HTTP
- AND it does not take the PROXY source address as the client address

#### Scenario: an untrusted peer is not asked for a header
- GIVEN `--proxy-protocol` is on and the TCP peer is outside every trusted CIDR
- WHEN the client sends an ordinary HTTP request
- THEN the server answers that request
- AND a connection that begins with a PROXY line is parsed as HTTP, not as a trusted header

#### Scenario: a trusted peer that sends HTTP first is not served
- GIVEN `--proxy-protocol` is on and the TCP peer is inside a trusted CIDR
- WHEN the first bytes are an HTTP request
- THEN the connection is closed and the client receives no HTTP response

#### Scenario: the accept loop ending fails the HTTP task
- GIVEN `--proxy-protocol` is on and the server is not shutting down
- WHEN the accept loop or its queue ends
- THEN the HTTP task returns an error

#### Scenario: a stalled trusted peer does not stall another connection
- GIVEN `--proxy-protocol` is on and the TCP peer is inside a trusted CIDR
- WHEN one trusted connection sends no bytes, and another trusted connection sends a valid PROXY header and an HTTP request before the 5 second timeout
- THEN the second request is served while the first connection is still open

#### Scenario: a mesh upgrade follows an accepted header
- GIVEN `--proxy-protocol` is on, the TCP peer is inside a trusted CIDR, and mesh signalling is on
- WHEN the connection begins with a valid PROXY header naming a source address and then upgrades `GET /mesh/v1`
- THEN the upgrade succeeds
- AND the observed source is that PROXY address
