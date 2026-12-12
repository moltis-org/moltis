package org.moltis.android;

import java.nio.charset.StandardCharsets;
import java.time.Instant;
import java.util.Arrays;
import java.util.Base64;

import org.json.JSONArray;
import org.json.JSONObject;

/** Unit checks for the app's offline invitation and authenticated comparison boundary. */
public final class InvitationContract {
    private static final Instant NOW = Instant.parse("2027-01-15T08:00:00Z");
    private static final String PREFIX = "moltis-pair:";
    private static final String PIN = "JXRJzy_A1yOxiGA8jHFnf78FLW59zl-08OK49V1jrL4";

    private static String encode(byte[] data) {
        return Base64.getUrlEncoder().withoutPadding().encodeToString(data);
    }

    private static String wire(JSONObject data) {
        return PREFIX + encode(data.toString().getBytes(StandardCharsets.UTF_8));
    }

    private interface Check { void run() throws Exception; }

    private static void reject(Check check) throws Exception {
        try {
            check.run();
            throw new AssertionError("Accepted an invalid invitation or comparison");
        } catch (PairingInvitation.Failure expected) {
            if (expected.getCause() != null || expected.getMessage().contains("sensitive"))
                throw new AssertionError("Parser error disclosed input");
        }
    }

    public static void main(String[] args) throws Exception {
        byte[] identity = new byte[1216];
        for (int i = 0; i < identity.length; i++) identity[i] = (byte) i;
        String key = encode(Arrays.copyOf(identity, 32));
        JSONObject data = new JSONObject().put("v", 1).put("route", key).put("secret", key)
                .put("hostX25519", key).put("hostFingerprint", PIN)
                .put("relays", new JSONArray().put("https://relay.example"))
                .put("expiresAt", "2027-01-15T08:01:00.123+00:00");
        String text = wire(data);
        PairingInvitation invitation = PairingInvitation.parse(text, NOW);
        if (!invitation.expiresAt.equals(NOW.plusMillis(60123)) || invitation.relays.size() != 1
                || !invitation.displayFingerprint().startsWith("257449cf 2fc0d723 ")
                || invitation.displayFingerprint().length() != 71)
            throw new AssertionError("Invalid preview");
        PairingInvitation.Comparison comparison = invitation.compare(identity, "001234", NOW);
        if (!"001234".equals(comparison.displayCode(invitation, NOW))) throw new AssertionError("Leading zero lost");
        reject(() -> comparison.displayCode(PairingInvitation.parse(text, NOW), NOW));
        reject(() -> comparison.displayCode(invitation, invitation.expiresAt));
        reject(() -> invitation.compare(identity, "123456", invitation.expiresAt));
        reject(() -> PairingInvitation.parse(text, invitation.expiresAt));
        reject(() -> invitation.compare(new byte[32], "123456", NOW));
        for (String code : new String[]{"", "12345", "1234567", "12345a", "１２３４５６", "12345 "})
            reject(() -> invitation.compare(identity, code, NOW));
        byte[] changed = identity.clone();
        changed[1215] ^= 1;
        reject(() -> invitation.compare(changed, "123456", NOW));
        PairingInvitation other = PairingInvitation.parse(wire(new JSONObject(data.toString())
                .put("hostX25519", encode(new byte[32]))), NOW);
        reject(() -> other.compare(identity, "123456", NOW));

        for (String invalid : new String[]{"", "https://example.org", text + "=", PREFIX + "x".repeat(8192),
                PREFIX + encode(new byte[]{(byte) 0xff}), PREFIX + encode((data + " sensitive").getBytes(StandardCharsets.UTF_8))})
            reject(() -> PairingInvitation.parse(invalid, NOW));
        for (String name : new String[]{"route", "secret", "hostFingerprint", "hostX25519"}) {
            for (String value : new String[]{"x", key + "=", key.substring(0, 42) + "9", "/".repeat(43)})
                reject(() -> PairingInvitation.parse(wire(new JSONObject(data.toString()).put(name, value)), NOW));
        }
        for (String origin : new String[]{"http://example.org", "https://sensitive@example.org",
                "https://example.org/path", "https://example.org?a", "https://example.org#b", "https://example.org:0"})
            reject(() -> PairingInvitation.parse(wire(new JSONObject(data.toString())
                    .put("relays", new JSONArray().put(origin))), NOW));
        for (JSONObject invalid : new JSONObject[]{
                new JSONObject(data.toString()).put("v", 2), new JSONObject(data.toString()).put("v", "1"),
                new JSONObject(data.toString()).put("token", "sensitive"),
                new JSONObject(data.toString()).put("code", "123456"),
                new JSONObject(data.toString()).put("relays", new JSONArray()),
                new JSONObject(data.toString()).put("relays", new JSONArray().put("https://a.example")
                        .put("https://b.example").put("https://c.example").put("https://d.example")),
                new JSONObject(data.toString()).put("expiresAt", "2027-01-15T09:01:00+01:00"),
                new JSONObject(data.toString()).put("expiresAt", "2027-01-15T08:01:00")
        }) reject(() -> PairingInvitation.parse(wire(invalid), NOW));
        PairingInvitation.parse(wire(data.put("expiresAt", "2027-01-15T08:01:00Z")), NOW);
        System.out.println("Invitation preview, canonical fields, UTC expiry, both host pins and comparison binding passed.");
    }
}
