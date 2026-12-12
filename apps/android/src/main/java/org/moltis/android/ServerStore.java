package org.moltis.android;

import android.content.SharedPreferences;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;

import java.nio.charset.StandardCharsets;
import java.security.KeyStore;
import java.util.Base64;
import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

final class ServerStore {
    private static final String ALIAS = "org.moltis.android.servers";
    private final SharedPreferences preferences;

    ServerStore(SharedPreferences preferences) { this.preferences = preferences; }

    private SecretKey key() throws Exception {
        KeyStore store = KeyStore.getInstance("AndroidKeyStore");
        store.load(null);
        SecretKey existing = (SecretKey) store.getKey(ALIAS, null);
        if (existing != null) return existing;
        KeyGenerator generator = KeyGenerator.getInstance("AES", "AndroidKeyStore");
        generator.init(new KeyGenParameterSpec.Builder(ALIAS,
                KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).build());
        return generator.generateKey();
    }

    synchronized void save(String id, String token) throws Exception {
        preferences.edit().putString(id, encrypt(key(), id, token)).apply();
    }

    static String encrypt(SecretKey key, String id, String token) throws Exception {
        Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
        cipher.init(Cipher.ENCRYPT_MODE, key);
        cipher.updateAAD(id.getBytes(StandardCharsets.UTF_8));
        byte[] encrypted = cipher.doFinal(token.getBytes(StandardCharsets.UTF_8));
        return Base64.getEncoder().encodeToString(cipher.getIV()) + "." + Base64.getEncoder().encodeToString(encrypted);
    }

    synchronized String load(String id, String legacyOrigin) throws Exception {
        if (!preferences.contains(id) && preferences.contains(legacyOrigin)) {
            save(id, decrypt(legacyOrigin));
            preferences.edit().remove(legacyOrigin).apply();
        }
        return decrypt(id);
    }

    synchronized void forget(String id, String origin) {
        preferences.edit().remove(id).remove(origin).apply();
    }

    private String decrypt(String id) throws Exception {
        return decrypt(key(), id, preferences.getString(id, ""));
    }

    static String decrypt(SecretKey key, String id, String stored) throws Exception {
        String[] parts = stored.split("\\.", 2);
        if (parts.length != 2) throw new IllegalStateException("Enter the API key again");
        Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
        cipher.init(Cipher.DECRYPT_MODE, key, new GCMParameterSpec(128, Base64.getDecoder().decode(parts[0])));
        cipher.updateAAD(id.getBytes(StandardCharsets.UTF_8));
        return new String(cipher.doFinal(Base64.getDecoder().decode(parts[1])), StandardCharsets.UTF_8);
    }
}
