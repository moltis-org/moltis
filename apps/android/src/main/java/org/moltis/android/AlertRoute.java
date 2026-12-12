package org.moltis.android;

import java.util.UUID;

/** The launcher is exported. Only a matching, locally issued ticket can select a conversation. */
final class AlertRoute {
    final String serverId;
    final String session;
    final String ticket;

    AlertRoute(String serverId, String session) {
        this(serverId, session, UUID.randomUUID().toString());
    }

    private AlertRoute(String serverId, String session, String ticket) {
        this.serverId = serverId;
        this.session = session;
        this.ticket = ticket;
    }

    String saved() {
        return ticket + "/" + serverId + "/" + session;
    }

    static AlertRoute resolve(String saved, String serverId, String ticket) {
        if (saved == null || serverId == null || ticket == null || ticket.length() != 36) return null;
        String prefix = ticket + "/" + serverId + "/";
        if (!saved.startsWith(prefix) || saved.length() == prefix.length()) return null;
        return new AlertRoute(serverId, saved.substring(prefix.length()), ticket);
    }

    static boolean targets(String saved, String serverId, String session) {
        if (saved == null || saved.length() <= 36) return false;
        AlertRoute route = resolve(saved, serverId, saved.substring(0, 36));
        return route != null && route.session.equals(session);
    }
}
