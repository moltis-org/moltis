package org.moltis.android;

import java.util.Objects;

/** A null session identifies the server's session list, where alert consent is requested. */
final class ScreenOwner {
    private final String server;
    private final String session;

    ScreenOwner(String server, String session) {
        this.server = Objects.requireNonNull(server);
        this.session = session;
    }

    boolean matches(String serverId, String sessionKey) {
        return server.equals(serverId) && Objects.equals(session, sessionKey);
    }
}
