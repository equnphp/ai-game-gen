package com.aimeta.gamegen;

import android.app.Instrumentation;
import android.os.Bundle;
import android.os.Looper;
import com.aimeta.gamegen.opencode.OfflineServiceAssets;
import com.aimeta.gamegen.opencode.OfflineWorkerSession;

import java.nio.charset.StandardCharsets;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.UUID;
import java.util.concurrent.atomic.AtomicReference;

/** 在目标 APK 进程内直接验证 turn worker 的真实消息事务，不经过模型或 Binder。 */
public final class OfflineTurnWorkerProbeInstrumentation extends Instrumentation {
    @Override public void onCreate(Bundle arguments) { super.onCreate(arguments); start(); }

    @Override public void onStart() {
        Bundle result = new Bundle();
        AtomicReference<Throwable> failure = new AtomicReference<>();
        Thread thread = new Thread(() -> {
            OfflineWorkerSession worker = null;
            try {
                if (Looper.myLooper() == Looper.getMainLooper()) throw new IllegalStateException("probe on main");
                OfflineServiceAssets assets = OfflineServiceAssets.load(getTargetContext());
                String principal = UUID.randomUUID().toString();
                String project = UUID.randomUUID().toString();
                String store = UUID.randomUUID().toString();
                String epoch = UUID.randomUUID().toString();
                long deadline = System.nanoTime() + 30_000_000_000L;
                worker = assets.startWorker(getTargetContext(), principal, project, store, epoch, deadline);
                String bindingHash = assets.bindingHash(principal, project, store);
                String stable = assets.stableBinding(principal, project, store);
                Map<String, Object> db = assets.dbBinding(principal, project, store);
                OfflineWorkerSession.WorkerReply init = worker.call("initStore", UUID.randomUUID().toString(),
                        bindingHash, stable, "0", null, map("dbBinding", db, "toMigrationsHash", assets.migrationsHash()),
                        new byte[0], deadline);
                byte[] image = init.body;
                String imageHash = OfflineWorkerSession.digest(image);
                String local = UUID.randomUUID().toString();
                OfflineWorkerSession.WorkerReply created = worker.call("createSession", UUID.randomUUID().toString(),
                        bindingHash, stable, "1", imageHash, map("dbBinding", db, "localSessionId", local),
                        image, deadline);
                String upstream = String.valueOf(created.data.get("upstreamSessionId"));
                image = created.body;
                imageHash = OfflineWorkerSession.digest(image);
                String turn = UUID.randomUUID().toString();
                String startRequest = UUID.randomUUID().toString();
                String planHash = OfflineWorkerSession.digest("plan".getBytes(StandardCharsets.UTF_8));
                String inputHash = OfflineWorkerSession.digest("input".getBytes(StandardCharsets.UTF_8));
                OfflineWorkerSession.WorkerReply started = worker.call("persistTurnStart", startRequest,
                        bindingHash, stable, "2", imageHash, map("dbBinding", db, "turnId", turn,
                        "startRequestId", startRequest, "planHash", planHash, "localSessionId", local,
                        "upstreamSessionId", upstream, "userMessageId", "msg_test_user", "userText", "create a box",
                        "modelCallId", UUID.randomUUID().toString(), "inputHash", inputHash,
                        "grantHash", OfflineWorkerSession.digest("grant".getBytes(StandardCharsets.UTF_8)),
                        "startParamsHash", OfflineWorkerSession.digest("start".getBytes(StandardCharsets.UTF_8))),
                        image, deadline);
                require("written".equals(started.data.get("outcome")) && started.data.get("modelDispatch") instanceof Map, "start not written");
                image = started.body;
                imageHash = OfflineWorkerSession.digest(image);
                byte[] suffix = "{\"proposalJson\":\"{\\\"target\\\":\\\"box\\\"}\"}".getBytes(StandardCharsets.UTF_8);
                String resultHash = OfflineWorkerSession.digest(suffix);
                OfflineWorkerSession.WorkerReply completed = worker.callTurnResult(startRequest, bindingHash, stable,
                        "3", imageHash, map("dbBinding", db, "turnId", turn, "startRequestId", startRequest,
                        "planHash", planHash, "resultHash", resultHash, "resultBytes", suffix.length),
                        image, suffix, resultHash, deadline);
                require("written".equals(completed.data.get("outcome")), "result not written");
                image = completed.body;
                imageHash = OfflineWorkerSession.digest(image);
                OfflineWorkerSession.WorkerReply inspected = worker.call("inspectTurn", UUID.randomUUID().toString(),
                        bindingHash, stable, "4", imageHash, map("dbBinding", db, "turnId", turn,
                        "startRequestId", startRequest, "planHash", planHash), image, deadline);
                Map<?, ?> completion = (Map<?, ?>) inspected.data.get("completion");
                require(completion != null && "completed".equals(((Map<?, ?>) completion.get("marker")).get("state")), "completion missing");
                OfflineWorkerSession.WorkerReply page = worker.call("readSession", UUID.randomUUID().toString(),
                        bindingHash, stable, "5", imageHash, map("dbBinding", db, "upstreamSessionId", upstream,
                        "limit", 100), image, deadline);
                List<Object> messages = OfflineWorkerSession.readArray(page.body);
                require(messages.size() == 2, "message count");
                Map<?, ?> user = (Map<?, ?>) messages.get(0);
                Map<?, ?> assistant = (Map<?, ?>) messages.get(1);
                require("user".equals(((Map<?, ?>) user.get("info")).get("role")), "user role");
                require("assistant".equals(((Map<?, ?>) assistant.get("info")).get("role"))
                        && "msg_test_user".equals(((Map<?, ?>) assistant.get("info")).get("parentID")), "assistant parent");
                result.putString("stream", "OPENCODE_TURN_WORKER_PROBE_OK");
                result.putString("turnId", turn);
                result.putString("assistantMessageId", String.valueOf(((Map<?, ?>) assistant.get("info")).get("id")));
                result.putString("resultHash", resultHash);
            } catch (Throwable error) {
                failure.set(error);
                result.putString("stream", "OPENCODE_TURN_WORKER_PROBE_FAILED: " + error);
            } finally {
                if (worker != null) worker.close();
            }
        }, "OpenCodeTurnWorkerProbe");
        thread.start();
        try { thread.join(45_000L); } catch (InterruptedException error) { failure.set(error); }
        Throwable error = failure.get();
        if (error != null) {
            result.putString("error", error.toString());
            result.putString("stream", "OPENCODE_TURN_WORKER_PROBE_FAILED: " + error);
            finish(1, result);
        } else finish(0, result);
    }

    private static Map<String, Object> map(Object... values) {
        Map<String, Object> result = new LinkedHashMap<>();
        for (int i = 0; i < values.length; i += 2) result.put(String.valueOf(values[i]), values[i + 1]);
        return result;
    }

    private static void require(boolean condition, String message) {
        if (!condition) throw new IllegalStateException(message);
    }
}