package org.moltis.android;

import java.io.BufferedReader;
import java.io.InputStreamReader;
import java.net.URI;
import java.util.Map;
import java.util.concurrent.*;
import java.util.function.Predicate;
import org.json.JSONArray;
import org.json.JSONObject;
import okhttp3.OkHttpClient;

/** Exercises the app's WebSocket client with independent, real gateway connections. */
public final class SocketContract {
    static final class Probe implements SessionSocket.Listener, AutoCloseable {
        final ScheduledExecutorService executor = Executors.newSingleThreadScheduledExecutor();
        final BlockingQueue<Map<String, String>> pending = new LinkedBlockingQueue<>();
        final BlockingQueue<JSONObject> events = new LinkedBlockingQueue<>();
        final CompletableFuture<Void> ready = new CompletableFuture<>();
        final CompletableFuture<String> lost = new CompletableFuture<>();
        final SessionSocket socket;
        final BlockingQueue<Boolean> bindings = new LinkedBlockingQueue<>();
        volatile String history;
        volatile Throwable failure;

        Probe(OkHttpClient http, URI origin, String token, String key) throws Exception {
            socket = new SessionSocket(key, new SessionSocket.Loop() {
                public void execute(Runnable task) { if (!executor.isShutdown()) executor.execute(task); }
                public void later(Runnable task, long ms) { executor.schedule(task, ms, TimeUnit.MILLISECONDS); }
            }, this);
            executor.submit(() -> socket.connect(http, origin, token)).get();
            try { ready.get(10, TimeUnit.SECONDS); }
            catch (Exception e) { close(); throw e; }
        }
        public void ready() { bindings.add(true); ready.complete(null); }
        public void history(String text) { history = text; }
        public void approvals(Map<String, String> requests) { pending.add(requests); }
        public void chat(JSONObject event) { events.add(event); }
        public void error(String message) { failure = new AssertionError(message); }
        public void disconnected(String message, boolean unauthorized, boolean retry) {
            lost.complete(message);
            ready.completeExceptionally(new AssertionError(message));
        }

        String send(String text) throws Exception {
            CompletableFuture<String> ack = new CompletableFuture<>();
            executor.execute(() -> socket.send(SessionSocket.fields("text", text), (value, error) -> {
                if (error != null) ack.completeExceptionally(new AssertionError(error));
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

    public static void main(String[] args) throws Exception {
        URI origin = URI.create(args[0]);
        BufferedReader input = new BufferedReader(new InputStreamReader(System.in));
        String token = input.readLine();
        String limited = input.readLine();
        String session = "android-approval";
        String command = "printf android-session-test";
        OkHttpClient http = new OkHttpClient.Builder().followRedirects(false).build();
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
                String deniedRun = second.send("/sh printf android-denied");
                String deny = until(second.pending, rows -> rows.containsValue("printf android-denied"), 10).keySet().iterator().next();
                second.decide(deny, false);
                until(second.pending, Map::isEmpty, 10);
                until(second.events, event -> deniedRun.equals(event.optString("runId"))
                        && "tool_call_end".equals(event.optString("state")) && event.has("success") && !event.optBoolean("success"), 10);
                second.bindings.clear();
                java.nio.file.Files.createFile(java.nio.file.Path.of(args[1]));
                second.lost.get(10, TimeUnit.SECONDS);
                until(second.bindings, value -> value, 25);
                if (!second.history.contains("/sh " + command)) throw new AssertionError("Failed to rebind the saved session");
                if (!reader.pending.isEmpty() || other.pending.stream().anyMatch(rows -> !rows.isEmpty())
                        || !other.events.isEmpty()) throw new AssertionError("Session or capability filter failed");
            }
            System.out.println("Allowed and denied real approvals; pending decision recovered across sockets; daemon restart, scope and session isolation passed.");
            if (args.length > 2) {
                try (Probe stream = new Probe(http, origin, token, "android-model")) {
                    String run = stream.send("Reply with one short greeting. Use no tools.");
                    if (run.isBlank()) throw new AssertionError("Missing accepted run ID");
                    until(stream.events, e -> run.equals(e.optString("runId")) && "delta".equals(e.optString("state"))
                            && !e.optString("text").isEmpty(), 150);
                    until(stream.events, e -> run.equals(e.optString("runId")) && "final".equals(e.optString("state")), 50);
                    System.out.println("Real local inference returned a nonempty text delta and final for the acknowledged run.");
                }
            }
        } finally {
            http.dispatcher().executorService().shutdownNow();
            http.connectionPool().evictAll();
        }
    }
}
