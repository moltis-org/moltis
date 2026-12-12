package org.moltis.android;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;
import org.json.JSONTokener;

import java.net.URI;
import java.nio.ByteBuffer;
import java.nio.charset.CharacterCodingException;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.time.Instant;
import java.time.OffsetDateTime;
import java.time.format.DateTimeParseException;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Base64;
import java.util.Collections;
import java.util.List;
import java.util.Locale;

/** A local preview. Only public identity pins, relay origins and expiry survive parsing. */
final class PairingInvitation {
    static final int MAX_LENGTH = 8192;
    private static final String PREFIX = "moltis-pair:";
    private static final String INVALID = "Invalid pairing invitation.";
    private static final String CHANGED = "Host identity changed. Check the host before pairing.";
    static final String EXPIRED = "Invitation expired. Create a new one on the host.";

    final List<URI> relays;
    final Instant expiresAt;
    private final byte[] hostKey;
    private final byte[] fingerprint;

    static final class Failure extends Exception {
        private Failure(String message) { super(message); }
    }

    private PairingInvitation(List<URI> relays, Instant expiresAt, byte[] hostKey, byte[] fingerprint) {
        this.relays = Collections.unmodifiableList(relays);
        this.expiresAt = expiresAt;
        this.hostKey = hostKey;
        this.fingerprint = fingerprint;
    }

    static PairingInvitation parse(String text, Instant now) throws Failure {
        if (text == null || text.length() > MAX_LENGTH || !text.startsWith(PREFIX)) throw new Failure(INVALID);
        try {
            byte[] bytes = decode(text.substring(PREFIX.length()));
            String json = StandardCharsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(bytes)).toString();
            JSONTokener tokens = new JSONTokener(json);
            if (!(tokens.nextValue() instanceof JSONObject data) || tokens.nextClean() != 0 || data.length() != 7)
                throw new Failure(INVALID);
            if (!Integer.valueOf(1).equals(data.get("v"))) throw new Failure("Unsupported invitation version.");
            JSONArray origins = data.getJSONArray("relays");
            if (origins.length() < 1 || origins.length() > 3) throw new Failure(INVALID);
            List<URI> relays = new ArrayList<>();
            for (int i = 0; i < origins.length(); i++) {
                if (!(origins.get(i) instanceof String origin) || !origin.equals(origin.trim()))
                    throw new Failure(INVALID);
                relays.add(Gateway.origin(origin));
            }
            field(data, "route");
            field(data, "secret");
            String expiry = data.getString("expiresAt");
            if (!expiry.matches("[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}"
                    + "(?:[.][0-9]{1,9})?(?:Z|[+]00:00)")) throw new Failure(INVALID);
            Instant expiresAt = OffsetDateTime.parse(expiry).toInstant();
            if (!expiresAt.isAfter(now)) throw new Failure(EXPIRED);
            return new PairingInvitation(relays, expiresAt, field(data, "hostX25519"), field(data, "hostFingerprint"));
        } catch (IllegalArgumentException | CharacterCodingException | JSONException | DateTimeParseException e) {
            // Parser exceptions can include the original invitation.
            throw new Failure(INVALID);
        }
    }

    private static byte[] decode(String value) throws Failure {
        byte[] bytes = Base64.getUrlDecoder().decode(value);
        if (!Base64.getUrlEncoder().withoutPadding().encodeToString(bytes).equals(value)) throw new Failure(INVALID);
        return bytes;
    }

    private static byte[] field(JSONObject data, String name) throws JSONException, Failure {
        if (!(data.get(name) instanceof String value)) throw new Failure(INVALID);
        byte[] result = decode(value);
        if (result.length != 32) throw new Failure(INVALID);
        return result;
    }

    String displayFingerprint() {
        StringBuilder hex = new StringBuilder();
        for (int i = 0; i < fingerprint.length; i++) {
            if (i > 0 && i % 4 == 0) hex.append(' ');
            hex.append(String.format(Locale.ROOT, "%02x", fingerprint[i]));
        }
        return hex.toString();
    }

    // Only an authenticated Sheprd handshake can supply this identity and code.
    // Validate the X25519 pin and the digest of the complete X25519 + ML-KEM identity.
    Comparison compare(byte[] authenticatedIdentity, String code, Instant now) throws Failure {
        if (!expiresAt.isAfter(now)) throw new Failure(EXPIRED);
        if (code == null || !code.matches("[0-9]{6}") || authenticatedIdentity == null
                || authenticatedIdentity.length != 1216) throw new Failure(INVALID);
        try {
            MessageDigest digest = MessageDigest.getInstance("SHA-256");
            digest.update("sheprd-tunnel/identity/v1\0".getBytes(StandardCharsets.UTF_8));
            if (!MessageDigest.isEqual(hostKey, Arrays.copyOf(authenticatedIdentity, 32))
                    || !MessageDigest.isEqual(fingerprint, digest.digest(authenticatedIdentity))) {
                throw new Failure(CHANGED);
            }
        } catch (NoSuchAlgorithmException e) {
            throw new Failure("Cannot check host identity.");
        }
        return new Comparison(this, code);
    }

    static final class Comparison {
        private final PairingInvitation owner;
        private final String code;

        private Comparison(PairingInvitation owner, String code) {
            this.owner = owner;
            this.code = code;
        }

        String displayCode(PairingInvitation invitation, Instant now) throws Failure {
            if (owner != invitation) throw new Failure(CHANGED);
            if (!owner.expiresAt.isAfter(now)) throw new Failure(EXPIRED);
            return code;
        }
    }
}
