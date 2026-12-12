package org.moltis.android;

import java.io.BufferedReader;
import java.io.ByteArrayInputStream;
import java.io.InputStreamReader;
import java.io.PipedInputStream;
import java.io.PipedOutputStream;
import java.net.URI;
import java.nio.charset.StandardCharsets;
import java.util.Map;
import java.util.concurrent.*;
import java.util.function.Predicate;
import org.json.JSONArray;
import org.json.JSONObject;
import okhttp3.OkHttpClient;
import okhttp3.Request;
import okhttp3.RequestBody;
import okhttp3.Response;
import okhttp3.WebSocket;
import okhttp3.WebSocketListener;

/** Exercises the app's WebSocket client with independent, real gateway connections. */
public final class SocketContract {
    static final class Probe implements SessionSocket.Listener, AutoCloseable {
        final ScheduledExecutorService executor = Executors.newSingleThreadScheduledExecutor();
        final BlockingQueue<Map<String, String>> pending = new LinkedBlockingQueue<>();
        final BlockingQueue<String> transcripts = new LinkedBlockingQueue<>();
        final BlockingQueue<JSONObject> events = new LinkedBlockingQueue<>();
        final CompletableFuture<Void> ready = new CompletableFuture<>();
        final BlockingQueue<Boolean> disconnects = new LinkedBlockingQueue<>();
        final SessionSocket socket;
        final BlockingQueue<Boolean> bindings = new LinkedBlockingQueue<>();
        volatile String history;
        volatile boolean truncated;
        volatile int dropped;
        volatile Throwable failure;
        final CompletableFuture<Boolean> revoked = new CompletableFuture<>();

        Probe(OkHttpClient http, URI origin, String token, String key) throws Exception {
            this(http, origin, token, key, true);
        }

        Probe(OkHttpClient http, URI origin, String token, String key, boolean awaitReady) throws Exception {
            socket = new SessionSocket(key, new SessionSocket.Loop() {
                public void execute(Runnable task) { if (!executor.isShutdown()) executor.execute(task); }
                public void later(Runnable task, long ms) { executor.schedule(task, ms, TimeUnit.MILLISECONDS); }
            }, this);
            executor.submit(() -> socket.connect(http, origin, token)).get();
            if (!awaitReady) return;
            try { ready.get(10, TimeUnit.SECONDS); }
            catch (Exception e) { close(); throw e; }
        }
        public void ready() { bindings.add(true); ready.complete(null); }
        public void history(String text, boolean partial, int count) {
            truncated = partial;
            dropped = count;
            history = text;
            transcripts.add(text);
        }
        public void approvals(Map<String, String> requests) { pending.add(requests); }
        public void chat(JSONObject event) { events.add(event); }
        public void error(String message) { failure = new AssertionError(message); }
        public void disconnected(String message, boolean unauthorized, boolean retry) {
            if (unauthorized && !retry) revoked.complete(true);
            disconnects.add(retry);
            ready.completeExceptionally(new AssertionError(message));
        }

        String send(String text) throws Exception {
            return send(SessionSocket.fields("text", text));
        }

        String send(JSONObject message) throws Exception {
            CompletableFuture<String> ack = new CompletableFuture<>();
            executor.execute(() -> socket.send(message, (value, error) -> {
                if (error != null) ack.completeExceptionally(new AssertionError(error));
                else if (!SessionSocket.accepted(value)) ack.completeExceptionally(new AssertionError("Rejected turn"));
                else ack.complete(((JSONObject) value).optString("runId"));
            }));
            return ack.get(20, TimeUnit.SECONDS);
        }

        void decide(String id, boolean allow) throws Exception {
            executor.submit(() -> socket.resolve(id, allow)).get();
        }

        public void close() {
            try { executor.submit(socket::close).get(2, TimeUnit.SECONDS); }
            catch (Exception e) { throw new AssertionError(e); }
            finally { executor.shutdownNow(); }
            if (failure != null) throw new AssertionError(failure);
        }
    }

    static <T> T until(BlockingQueue<T> queue, Predicate<T> matches, int seconds) throws Exception {
        long deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(seconds);
        while (true) {
            T item = queue.poll(deadline - System.nanoTime(), TimeUnit.NANOSECONDS);
            if (item == null) throw new AssertionError("Timed out waiting for gateway event");
            if (matches.test(item)) return item;
        }
    }

    private static void checkStream(Probe stream) throws Exception {
        String prompt = "Reply with one short greeting. Use no tools.";
        String previous = stream.history;
        String run = stream.send(prompt);
        if (run.isBlank()) throw new AssertionError("Missing accepted run ID");
        until(stream.events, e -> run.equals(e.optString("runId")) && "delta".equals(e.optString("state"))
                && !e.optString("text").isEmpty(), 85);
        JSONObject terminal = until(stream.events, e -> run.equals(e.optString("runId"))
                && "final".equals(e.optString("state")), 20);
        String answer = terminal.optString("text").trim();
        if (answer.isEmpty()) throw new AssertionError("Missing final answer");
        until(stream.transcripts, text -> text.length() > previous.length()
                && text.substring(previous.length()).contains(answer), 10);
        System.out.println("Matched acknowledged run, nonempty delta, final and restored answer.");
    }

    private static void checkStop(Probe stream) throws Exception {
        String run = stream.send("Count from one to one hundred in words. Use no tools.");
        CompletableFuture<JSONObject> stopped = new CompletableFuture<>();
        stream.executor.execute(() -> stream.socket.stop((value, error) -> {
            if (error != null) stopped.completeExceptionally(new AssertionError(error));
            else stopped.complete((JSONObject) value);
        }));
        JSONObject reply = stopped.get(10, TimeUnit.SECONDS);
        if (run.isBlank() || !reply.getBoolean("aborted") || !run.equals(reply.getString("runId")))
            throw new AssertionError("Stop did not cancel the acknowledged run");
        until(stream.events, e -> run.equals(e.optString("runId")) && "aborted".equals(e.optString("state")), 10);
        System.out.println("Active Stop returned the acknowledged run ID and its aborted event.");
    }

    private static void relay(OkHttpClient http) throws Exception {
        String port = System.getenv("TEST_RUNNER_MOLTIS_TEST_PORT");
        String token = System.getenv("TEST_RUNNER_MOLTIS_TEST_TOKEN");
        String key = System.getenv("TEST_RUNNER_MOLTIS_TEST_SESSION");
        String control = System.getenv("TEST_RUNNER_MOLTIS_TEST_CONTROL_PORT");
        String code = System.getenv("TEST_RUNNER_MOLTIS_TEST_PAIRING_CODE");
        if (code != null) {
            if (token != null || port != null || key != null || !code.matches("[0-9]{6}"))
                throw new AssertionError("Expected a six-digit code and no grant before confirmation");
            int controlPort = Integer.parseInt(control);
            JSONObject grant = control(http, controlPort, "confirm", code, 200);
            String pin = System.getenv("TEST_RUNNER_MOLTIS_TEST_HOST_FINGERPRINT");
            if (pin == null || !pin.matches("[A-Za-z0-9_-]{43}") || !pin.equals(grant.getString("hostFingerprint")))
                throw new AssertionError("Confirmed grant did not match the expected host");
            control(http, controlPort, "confirm", code, 409);
            token = grant.getString("token");
            key = grant.getString("session");
            port = grant.getString("port");
            System.out.println("Received pinned grant only after confirmation. Replay rejected.");
        }
        if (key == null || key.isBlank() || token == null || token.isBlank())
            throw new IllegalArgumentException("Missing relay fixture session or credential");
        URI origin = URI.create("http://127.0.0.1:" + Integer.parseInt(port));
        if (control == null) checkConversation(http, origin, token, key);
        else checkEnrollment(http, origin, token, key, Integer.parseInt(control), code != null);
    }

    private static JSONObject control(OkHttpClient http, int port, String operation, String body, int expected)
            throws Exception {
        String bearer = System.getenv("TEST_RUNNER_MOLTIS_TEST_CONTROL_TOKEN");
        if (bearer == null || bearer.isBlank()) throw new IllegalArgumentException("Missing control credential");
        Request request = new Request.Builder().url("http://127.0.0.1:" + port + "/" + operation)
                .header("Authorization", "Bearer " + bearer).post(RequestBody.create(body, null)).build();
        try (Response response = http.newCall(request).execute()) {
            if (response.code() != expected) throw new AssertionError(operation + " failed: " + response.code());
            return expected == 200 ? new JSONObject(response.body().string()) : null;
        }
    }

    private static void checkEnrollment(OkHttpClient http, URI origin, String token, String key, int port, boolean scoped)
            throws Exception {
        try (Probe session = new Probe(http, origin, token, key)) {
            String history = session.history;
            if (history.isBlank()) throw new AssertionError("Missing paired transcript");
            if (scoped) {
                String command = "printf android-paired";
                String run = session.send("/sh " + command);
                Map<String, String> pending = until(session.pending, rows -> rows.containsValue(command), 10);
                if (pending.size() != 1) throw new AssertionError("Unexpected paired approval");
                session.decide(pending.keySet().iterator().next(), false);
                until(session.events, event -> run.equals(event.optString("runId"))
                        && "tool_call_end".equals(event.optString("state"))
                        && !event.optBoolean("success", true), 10);
                until(session.events, event -> run.equals(event.optString("runId"))
                        && "final".equals(event.optString("state")), 10);
                history = until(session.transcripts, text -> text.contains(command), 10);
                System.out.println("Paired credential resolved a scoped approval and the matching tool was denied.");
                byte[] contents = "Android relay upload".getBytes(StandardCharsets.UTF_8);
                JSONObject uploaded = Gateway.upload(origin, token, key, "relay.txt", "text/plain",
                        new ByteArrayInputStream(contents));
                if (uploaded.getLong("size_bytes") != contents.length
                        || !uploaded.getString("stored_filename").endsWith("relay.txt"))
                    throw new AssertionError("Incorrect paired upload metadata");
                CompletableFuture<Boolean> idle = new CompletableFuture<>();
                session.executor.execute(() -> session.socket.stop((value, error) -> idle.complete(
                        error == null && !((JSONObject) value).optBoolean("aborted", true))));
                if (!idle.get(10, TimeUnit.SECONDS) || !session.disconnects.isEmpty())
                    throw new AssertionError("Chat interrupted by paired upload");
                System.out.println("Uploaded the document and verified the original WebSocket still responds.");
            }
            session.bindings.clear();
            control(http, port, "restart", "", 204);
            until(session.disconnects, retry -> retry, 10);
            until(session.bindings, ready -> ready, 30);
            if (!history.equals(session.history)) throw new AssertionError("Paired session changed across restart");
            session.disconnects.clear();
            control(http, port, "revoke", "", 204);
            // A removed dial key looks offline. Verify an actual failed redial in that case.
            if (until(session.disconnects, retry -> true, 10)) until(session.disconnects, retry -> true, 20);
            if (!session.bindings.isEmpty()) throw new AssertionError("Revoked device reconnected");
            System.out.println("Paired socket restored identical history after restart and lost access on revocation.");
        }
    }

    private static void checkConversation(OkHttpClient http, URI origin, String token, String key) throws Exception {
        JSONArray entries = (JSONArray) Gateway.call(origin, token, "sessions.list", new JSONObject());
        boolean found = false;
        for (int i = 0; i < entries.length(); i++) found |= key.equals(entries.getJSONObject(i).getString("key"));
        if (!found) throw new AssertionError("Gateway did not return the seeded session");
        String completed;
        try (Probe stream = new Probe(http, origin, token, key)) {
            if (stream.history.isBlank()) throw new AssertionError("Missing seeded conversation");
            checkStream(stream);
            completed = stream.history;
        }
        try (Probe reopened = new Probe(http, origin, token, key)) {
            if (!completed.equals(reopened.history)) throw new AssertionError("Fresh connection lost session history");
        }
        System.out.println("Android listed the seeded session and reopened the completed transcript on a fresh connection.");
    }

    public static void main(String[] args) throws Exception {
        if (!SessionSocket.isRevocation(true, 4003) || SessionSocket.isRevocation(false, 4003)
                || SessionSocket.isRevocation(true, 1001) || SessionSocket.isRevocation(true, 1006))
            throw new AssertionError("Revocation must require an authenticated device removal");
        OkHttpClient http = new OkHttpClient.Builder().followRedirects(false).build();
        try {
            if (args[0].equals("--relay")) relay(http);
            else local(http, args);
        } finally {
            http.dispatcher().executorService().shutdownNow();
            http.connectionPool().evictAll();
        }
    }

    private static void checkFrameLimit(Probe session, URI origin, String token, String key) throws Exception {
        JSONObject rejected = SessionSocket.fields("ok", true, "payload",
                SessionSocket.fields("ok", false, "rejected", true, "reason", "private"));
        if (SessionSocket.accepted(rejected.get("payload"))
                || SessionSocket.accepted(SessionSocket.fields("rejected", true, "runId", "blocked"))
                || SessionSocket.accepted(SessionSocket.fields("ok", false, "queued", true))
                || SessionSocket.accepted(new JSONObject())
                || !SessionSocket.accepted(SessionSocket.fields("ok", true, "queued", true, "mode", "followup"))
                || !SessionSocket.accepted(SessionSocket.fields("runId", "accepted")))
            throw new AssertionError("Only an accepted turn can clear the draft");

        int limit = 524_288;
        JSONObject params = SessionSocket.fields("sessionKey", key, "text", "界\n\"\\");
        String frame = SessionSocket.requestFrame("101", "chat.send", params, limit);
        String exact = params.getString("text") + "a".repeat(limit - frame.getBytes(StandardCharsets.UTF_8).length);
        params.put("text", exact);
        if (SessionSocket.requestFrame("101", "chat.send", params, limit) == null
                || SessionSocket.requestFrame("101", "chat.send", params, limit - 1) != null
                || SessionSocket.requestFrame("101", "chat.send", params.put("text", exact + "a"), limit) != null)
            throw new AssertionError("Incorrect encoded request byte boundary");
        JSONObject image = SessionSocket.fields("text", "caption");
        Attachment.prepare(image, new ByteArrayInputStream(new byte[384 * 1024]), "large.png", "image/png",
                origin, token, key);
        // The image alone fills the 512 KiB wire limit after base64. The other
        // case is below that many UTF-16 characters but exceeds it in UTF-8.
        for (JSONObject message : new JSONObject[]{image, SessionSocket.fields("text", "界".repeat(180_000))}) {
            CompletableFuture<String> result = new CompletableFuture<>();
            session.executor.execute(() -> session.socket.send(message, (v, error) -> result.complete(error)));
            if (!"Message too large. Shorten the text or choose a smaller image.".equals(result.get(5, TimeUnit.SECONDS))
                    || !session.disconnects.isEmpty())
                throw new AssertionError("Oversized send did not fail locally on the existing socket");
        }
        System.out.println("Rejected oversized encoded image and multibyte text before sending.");
    }

    private static JSONObject prepareWhileStopping(Probe session, URI origin, String token, String key)
            throws Exception {
        // The real HTTP request must consume the first bytes and wait for EOF
        // while the independent chat socket acknowledges Stop.
        ExecutorService uploads = Executors.newSingleThreadExecutor();
        try (PipedInputStream input = new PipedInputStream();
             PipedOutputStream output = new PipedOutputStream(input)) {
            byte[] bytes = "Android attachment".getBytes(StandardCharsets.UTF_8);
            output.write(bytes);
            Future<JSONObject> upload = uploads.submit(() -> {
                JSONObject message = SessionSocket.fields("text", "/sh printf android-denied");
                Attachment.prepare(message, input, "message.txt", "text/plain", origin, token, key);
                return message;
            });
            long deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(10);
            while (input.available() != 0 && !upload.isDone()) {
                if (System.nanoTime() >= deadline) throw new AssertionError("Upload did not start");
                Thread.sleep(10);
            }
            CompletableFuture<Boolean> idle = new CompletableFuture<>();
            session.executor.execute(() -> session.socket.stop((value, error) -> idle.complete(
                    error == null && !((JSONObject) value).getBoolean("aborted"))));
            if (!idle.get(5, TimeUnit.SECONDS) || upload.isDone())
                throw new AssertionError("Stop did not complete independently of upload");
            output.close();
            JSONObject message = upload.get(10, TimeUnit.SECONDS);
            JSONObject file = message.getJSONArray("_document_files").getJSONObject(0);
            if (file.getLong("size_bytes") != bytes.length || !file.getString("stored_filename").endsWith("message.txt"))
                throw new AssertionError("Wrong document on queued turn");
            System.out.println("Stop acknowledged while the HTTP document upload was blocked.");
            return message;
        } finally {
            uploads.shutdownNow();
        }
    }

    // Only change delivery order. Both the old snapshot and the intervening
    // turn come from the running gateway on the reader's own socket.
    private static final class DelayedSwitch extends OkHttpClient implements AutoCloseable {
        final CompletableFuture<Void> captured = new CompletableFuture<>();
        final CompletableFuture<Runnable> release = new CompletableFuture<>();

        @Override public void close() {
            dispatcher().executorService().shutdownNow();
            connectionPool().evictAll();
        }

        @Override public WebSocket newWebSocket(Request request, WebSocketListener target) {
            return super.newWebSocket(request, new WebSocketListener() {
                private String snapshot;
                @Override public void onOpen(WebSocket ws, Response response) { target.onOpen(ws, response); }
                @Override public void onClosing(WebSocket ws, int code, String reason) { target.onClosing(ws, code, reason); }
                @Override public void onFailure(WebSocket ws, Throwable error, Response response) {
                    target.onFailure(ws, error, response);
                }
                @Override public void onMessage(WebSocket ws, String text) {
                    try {
                        JSONObject frame = new JSONObject(text);
                        JSONObject payload = frame.optJSONObject("payload");
                        if (payload != null && payload.has("entry") && payload.has("history")) {
                            snapshot = text;
                            captured.complete(null);
                            return;
                        }
                        target.onMessage(ws, text);
                        if (snapshot != null && "chat".equals(frame.optString("event"))
                                && payload != null && "final".equals(payload.optString("state"))) {
                            release.complete(() -> target.onMessage(ws, snapshot));
                        }
                    } catch (org.json.JSONException e) {
                        release.completeExceptionally(e);
                    }
                }
            });
        }
    }

    private static void checkSwitchRace(OkHttpClient http, URI origin, String token, String limited) throws Exception {
        String key = "android-switch";
        try (var delayed = new DelayedSwitch(); var abandoned = new DelayedSwitch();
             Probe writer = new Probe(http, origin, token, key);
             Probe reader = new Probe(delayed, origin, limited, key, false);
             Probe old = new Probe(abandoned, origin, limited, key, false)) {
            delayed.captured.get(5, TimeUnit.SECONDS);
            abandoned.captured.get(5, TimeUnit.SECONDS);
            String command = "printf switch-race";
            String run = writer.send("/sh " + command);
            var approvals = until(writer.pending, rows -> rows.containsValue(command), 10);
            writer.decide(approvals.keySet().iterator().next(), false);
            Runnable release = delayed.release.get(10, TimeUnit.SECONDS);
            Runnable stale = abandoned.release.get(10, TimeUnit.SECONDS);
            old.executor.submit(old.socket::close).get();
            stale.run();
            for (Probe waiting : new Probe[]{reader, old}) {
                // Drain the listener callbacks already posted to each socket's loop.
                waiting.executor.submit(() -> {}).get();
                if (!waiting.events.isEmpty() || waiting.ready.isDone() || !waiting.transcripts.isEmpty())
                    throw new AssertionError("Unverified or abandoned selection displayed a turn");
            }
            release.run();
            reader.ready.get(5, TimeUnit.SECONDS);
            if (reader.truncated || reader.dropped != 0)
                throw new AssertionError("Complete switch marked as truncated");
            until(reader.events, e -> run.equals(e.optString("runId")) && "tool_call_end".equals(e.optString("state")), 5);
            until(reader.events, e -> run.equals(e.optString("runId")) && "final".equals(e.optString("state")), 5);
            String restored = until(reader.transcripts, text -> text.contains(command), 5);
            if (restored.indexOf(command) != restored.lastIndexOf(command))
                throw new AssertionError("Duplicated the recovered turn");
            System.out.println("Recovered the selected turn when its final event preceded the switch reply.");
        }
    }

    private static void local(OkHttpClient http, String[] args) throws Exception {
        URI origin = URI.create(args[0]);
        BufferedReader input = new BufferedReader(new InputStreamReader(System.in));
        String token = input.readLine();
        String limited = input.readLine();
        try (Probe large = new Probe(http, origin, limited, "android-long")) {
            if (large.history.contains("row-000 ") || !large.history.startsWith("You\nrow-004 ")
                    || !large.history.contains("row-123 "))
                throw new AssertionError("Expected a trimmed switch snapshot");
            if (!large.truncated || large.dropped != 4)
                throw new AssertionError("Missing notice for four omitted messages");
            large.executor.submit(large.socket::refreshHistory).get();
            String all = until(large.transcripts, text -> text.startsWith("You\nrow-000 "), 10);
            String[] rows = all.split("\\n\\n");
            if (large.truncated || large.dropped != 0 || rows.length != 124 || !large.disconnects.isEmpty())
                throw new AssertionError("Full history did not replace the trimmed snapshot");
            for (int i = 0; i < rows.length; i++) {
                if (!rows[i].startsWith(String.format(java.util.Locale.ROOT, "You\nrow-%03d ", i)))
                    throw new AssertionError("Duplicate or out-of-order message at " + i);
            }
            System.out.println("Loaded four omitted messages on the same socket and cleared the notice.");
        }
        checkSwitchRace(http, origin, token, limited);
        String session = "android-approval";
        String command = "printf android-session-test";
        try (Probe other = new Probe(http, origin, token, "other");
             Probe reader = new Probe(http, origin, limited, session)) {
            String id;
            try (Probe first = new Probe(http, origin, token, session)) {
                first.send("/sh " + command);
                Map<String, String> requests = until(first.pending, rows -> rows.containsValue(command), 10);
                id = requests.keySet().iterator().next();
                other.decide(id, true);
                reader.decide(id, true);
            }
            try (Probe second = new Probe(http, origin, token, session)) {
                until(second.pending, rows -> command.equals(rows.get(id)), 10);
                second.decide(id, true);
                until(second.pending, Map::isEmpty, 10);
                long deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(10);
                while (true) {
                    JSONArray rows = (JSONArray) Gateway.call(origin, token, "chat.history", SessionSocket.fields("sessionKey", session));
                    int sent = 0;
                    boolean executed = false;
                    for (int i = 0; i < rows.length(); i++) {
                        JSONObject row = rows.getJSONObject(i);
                        if (("user".equals(row.optString("role"))) && ("/sh " + command).equals(row.optString("content"))) sent++;
                        JSONObject result = row.optJSONObject("result");
                        executed |= result != null && result.optString("stdout").equals("android-session-test");
                    }
                    if (executed && sent == 1) break;
                    if (System.nanoTime() > deadline) throw new AssertionError("Expected one accepted turn and its command result");
                    Thread.sleep(50);
                }
                checkFrameLimit(second, origin, token, session);
                String deniedRun = second.send(prepareWhileStopping(second, origin, token, session));
                String deny = until(second.pending, rows -> rows.containsValue("printf android-denied"), 10).keySet().iterator().next();
                second.decide(deny, false);
                until(second.pending, Map::isEmpty, 10);
                until(second.events, event -> deniedRun.equals(event.optString("runId"))
                        && "tool_call_end".equals(event.optString("state")) && event.has("success") && !event.optBoolean("success"), 10);
                second.bindings.clear();
                reader.bindings.clear();
                java.nio.file.Files.createFile(java.nio.file.Path.of(args[1]));
                until(second.disconnects, retry -> retry, 10);
                until(second.bindings, value -> value, 25);
                until(reader.bindings, value -> value, 25);
                if (!second.history.contains("/sh " + command)) throw new AssertionError("Failed to rebind the saved session");
                if (!reader.pending.isEmpty() || other.pending.stream().anyMatch(rows -> !rows.isEmpty())
                        || !other.events.isEmpty()) throw new AssertionError("Session or capability filter failed");
            }
            System.out.println("Allowed and denied real approvals; pending decision recovered across sockets; daemon restart, scope and session isolation passed.");
            if (args.length > 2) {
                checkConversation(http, origin, limited, "main");
                try (Probe stream = new Probe(http, origin, token, "android-model")) {
                    checkStop(stream);
                }
            }
            java.nio.file.Files.createFile(java.nio.file.Path.of(args[1] + ".revoke"));
            reader.revoked.get(35, TimeUnit.SECONDS);
            CompletableFuture<String> rejected = new CompletableFuture<>();
            reader.executor.execute(() -> reader.socket.send(SessionSocket.fields("text", "must stay local"),
                    (value, error) -> rejected.complete(error)));
            if (rejected.get(2, TimeUnit.SECONDS) == null) throw new AssertionError("Revoked socket accepted a send");
            System.out.println("Active read/write socket detected revocation and stopped reconnecting.");
        }
    }
}
