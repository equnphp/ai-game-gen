import { createHash } from "node:crypto"
import type { LanguageModelV3 } from "@ai-sdk/provider"
import { and, eq } from "drizzle-orm/sql/expressions/conditions"
import z from "zod"
import { Identifier } from "../id/id"
import type { Database } from "../storage/db"
import type { MessageID, PartID, SessionID } from "./schema"
import { MessageTable, PartTable } from "./session.sql"
import { GameGenOfflineCreate } from "./gamegen-offline.sql"
import { GameGenTurnResult, GameGenTurnStart } from "./gamegen-turn.sql"
import { identity, verifyBoundSession } from "./offline-store"
import { insertMessageRow, insertPartRow } from "./message-write-core"

const uuid = z.string().regex(/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/)
const digest = z.string().regex(/^sha256:[0-9a-f]{64}$/)
const sessionID = z.string().regex(/^ses[A-Za-z0-9_-]{1,125}$/)
const messageID = z.string().regex(/^msg[A-Za-z0-9_-]{1,125}$/)
const startInput = z.strictObject({
  dbBinding: identity,
  turnId: uuid,
  startRequestId: uuid,
  planHash: digest,
  localSessionId: uuid,
  upstreamSessionId: sessionID,
  userMessageId: messageID,
  userText: z.string().min(1).refine((value) => Buffer.byteLength(value, "utf8") <= 8192, "userText UTF-8 超过 8192 字节"),
  modelCallId: uuid,
  inputHash: digest,
  grantHash: digest,
  startParamsHash: digest,
})
const resultInput = z.strictObject({
  dbBinding: identity,
  turnId: uuid,
  startRequestId: uuid,
  planHash: digest,
  resultHash: digest,
  resultBytes: z.number().int().min(1).max(262144),
})
const inspectInput = z.strictObject({
  dbBinding: identity,
  turnId: uuid,
  startRequestId: uuid,
  planHash: digest,
})
const resultDocument = z.strictObject({ proposalJson: z.string().min(1).refine(text => !text.includes("\0")) })
type Transaction = Database.TxOrDb
type StartRow = typeof GameGenTurnStart.$inferSelect
type ResultRow = typeof GameGenTurnResult.$inferSelect

export class GameGenTurnConflict extends Error {
  constructor() { super("OPENCODE_IPC_CONFLICT") }
}

// 受管 provider 适配：结果帧只消费同一 broker 已核文本，不自行联网或选工具。
class GameGenTurnLanguageModel implements LanguageModelV3 {
  readonly specificationVersion = "v3" as const
  readonly provider = "gamegen"
  readonly modelId = "android-turn"
  readonly supportedUrls = {}
  constructor(private readonly text: string) {}

  doGenerate() {
    return {
      content: [{ type: "text" as const, text: this.text }],
      finishReason: { unified: "stop" as const, raw: "stop" },
      usage: { inputTokens: 0, outputTokens: 0, totalTokens: 0, reasoningTokens: 0, cachedInputTokens: 0 },
      warnings: [],
    }
  }

  doStream() {
    const text = this.text
    const id = "msg_gamegen_turn"
    return {
      stream: new ReadableStream({
        start(controller) {
          controller.enqueue({ type: "stream-start", warnings: [] })
          controller.enqueue({ type: "text-start", id })
          controller.enqueue({ type: "text-delta", id, delta: text })
          controller.enqueue({ type: "text-end", id })
          controller.enqueue({
            type: "finish",
            usage: { inputTokens: 0, outputTokens: 0, totalTokens: 0, reasoningTokens: 0, cachedInputTokens: 0 },
            finishReason: { unified: "stop", raw: "stop" },
          })
          controller.close()
        },
      }),
    }
  }
}

function canonical(value: unknown): string {
  if (Array.isArray(value)) return "[" + value.map(canonical).join(",") + "]"
  if (value && typeof value === "object") {
    return "{" + Object.keys(value).sort().map((key) =>
      JSON.stringify(key) + ":" + canonical((value as Record<string, unknown>)[key])).join(",") + "}"
  }
  return JSON.stringify(value)
}

function sha(value: string | Uint8Array) {
  return "sha256:" + createHash("sha256").update(value).digest("hex")
}

function dispatch(row: StartRow) {
  return {
    turnId: row.turn_id,
    startRequestId: row.start_request_id,
    planHash: row.plan_hash,
    modelCallId: row.model_call_id,
    inputHash: row.input_hash,
    upstreamSessionId: row.upstream_session_id,
    userMessageId: row.user_message_id,
  }
}

function startReceipt(row: StartRow) {
  return {
    turnId: row.turn_id,
    startRequestId: row.start_request_id,
    planHash: row.plan_hash,
    modelCallId: row.model_call_id,
    inputHash: row.input_hash,
    requestHash: row.worker_request_hash,
    upstreamSessionId: row.upstream_session_id,
    marker: {
      userMessageId: row.user_message_id,
      assistantMessageId: null,
      resultHash: null,
      state: "started" as const,
    },
  }
}

function resultReceipt(row: ResultRow, start: StartRow) {
  return {
    turnId: row.turn_id,
    startRequestId: row.start_request_id,
    planHash: row.plan_hash,
    modelCallId: row.model_call_id,
    inputHash: row.input_hash,
    requestHash: row.worker_request_hash,
    upstreamSessionId: start.upstream_session_id,
    marker: {
      userMessageId: start.user_message_id,
      assistantMessageId: row.assistant_message_id,
      resultHash: row.result_hash,
      state: "completed" as const,
    },
  }
}

function readUser(tx: Transaction, row: StartRow) {
  const message = tx.select().from(MessageTable).where(and(
    eq(MessageTable.id, row.user_message_id),
    eq(MessageTable.session_id, row.upstream_session_id as SessionID),
  )).get()
  const part = tx.select().from(PartTable).where(and(
    eq(PartTable.message_id, row.user_message_id),
    eq(PartTable.session_id, row.upstream_session_id as SessionID),
  )).get()
  if (!message || message.data.role !== "user" || !part || part.data.type !== "text" || part.data.text !== row.user_text) {
    throw new GameGenTurnConflict()
  }
  return { message, part }
}

function readResult(tx: Transaction, start: StartRow, row: ResultRow) {
  const message = tx.select().from(MessageTable).where(and(
    eq(MessageTable.id, row.assistant_message_id),
    eq(MessageTable.session_id, start.upstream_session_id as SessionID),
  )).get()
  const part = tx.select().from(PartTable).where(and(
    eq(PartTable.message_id, row.assistant_message_id),
    eq(PartTable.session_id, start.upstream_session_id as SessionID),
  )).get()
  if (!message || !part || message.data.role !== "assistant"
    || message.data.parentID !== start.user_message_id
    || part.data.type !== "text" || part.data.text !== row.result_json
  ) {
    throw new GameGenTurnConflict()
  }
  return { message, part }
}

function sameStart(row: StartRow, input: z.infer<typeof startInput>, requestHash: string) {
  return row.start_request_id === input.startRequestId
    && row.plan_hash === input.planHash
    && row.local_session_id === input.localSessionId
    && row.upstream_session_id === input.upstreamSessionId
    && row.user_message_id === input.userMessageId
    && row.user_text === input.userText
    && row.model_call_id === input.modelCallId
    && row.input_hash === input.inputHash
    && row.grant_hash === input.grantHash
    && row.start_params_hash === input.startParamsHash
    && row.worker_request_hash === requestHash
}

export function persistTurnStart(tx: Transaction, raw: unknown, requestHash: string) {
  const input = startInput.parse(raw)
  verifyBoundSession(tx, input.dbBinding, input.upstreamSessionId as SessionID)
  const local = tx.select().from(GameGenOfflineCreate).where(and(
    eq(GameGenOfflineCreate.local_session_id, input.localSessionId),
    eq(GameGenOfflineCreate.upstream_session_id, input.upstreamSessionId as SessionID),
  )).get()
  if (!local) throw new GameGenTurnConflict()
  const existing = tx.select().from(GameGenTurnStart).where(eq(GameGenTurnStart.turn_id, input.turnId)).get()
  if (existing) {
    if (!sameStart(existing, input, requestHash)) throw new GameGenTurnConflict()
    readUser(tx, existing)
    return { outcome: "existing" as const, receipt: startReceipt(existing), modelDispatch: null }
  }
  const occupied = tx.select({ id: GameGenTurnStart.turn_id }).from(GameGenTurnStart).where(and(
    eq(GameGenTurnStart.start_request_id, input.startRequestId),
  )).get()
  const occupiedCall = tx.select({ id: GameGenTurnStart.turn_id }).from(GameGenTurnStart).where(and(
    eq(GameGenTurnStart.model_call_id, input.modelCallId),
  )).get()
  const occupiedMessage = tx.select({ id: GameGenTurnStart.turn_id }).from(GameGenTurnStart).where(and(
    eq(GameGenTurnStart.user_message_id, input.userMessageId),
  )).get()
  if (occupied || occupiedCall || occupiedMessage) throw new GameGenTurnConflict()
  // 同一事务先拒绝既有消息 ID，禁止 upsert 覆盖其他会话的消息。
  if (tx.select({ id: MessageTable.id }).from(MessageTable).where(eq(MessageTable.id, input.userMessageId)).get()) {
    throw new GameGenTurnConflict()
  }
  const now = Date.now()
  const userPart = Identifier.ascending("part") as PartID
  const userData = {
    role: "user" as const,
    time: { created: now },
    agent: "gamegen",
    model: { providerID: new GameGenTurnLanguageModel("").provider, modelID: new GameGenTurnLanguageModel("").modelId },
    // system 是可选字符串。没有系统提示时省略，避免历史消息页读回失败。
    tools: {},
  }
  insertMessageRow(tx, {
    id: input.userMessageId,
    sessionID: input.upstreamSessionId,
    time_created: now,
    data: userData,
  })
  insertPartRow(tx, {
    id: userPart,
    messageID: input.userMessageId,
    sessionID: input.upstreamSessionId,
    time_created: now,
    data: { type: "text", text: input.userText },
  })
  const row: StartRow = {
    turn_id: input.turnId,
    start_request_id: input.startRequestId,
    plan_hash: input.planHash,
    local_session_id: input.localSessionId,
    upstream_session_id: input.upstreamSessionId,
    user_message_id: input.userMessageId,
    user_text: input.userText,
    model_call_id: input.modelCallId,
    input_hash: input.inputHash,
    grant_hash: input.grantHash,
    start_params_hash: input.startParamsHash,
    worker_request_hash: requestHash,
    created_at: now,
  }
  const inserted = tx.insert(GameGenTurnStart).values(row).run()
  if (inserted.changes !== 1) throw new GameGenTurnConflict()
  return { outcome: "written" as const, receipt: startReceipt(row), modelDispatch: dispatch(row) }
}

type PreparedTurnResult = {
  input: z.infer<typeof resultInput>
  start: StartRow
  parsed: z.infer<typeof resultDocument>
  generatedText: string
}

export async function prepareTurnResult(db: Transaction, raw: unknown, resultSuffix: Uint8Array): Promise<PreparedTurnResult> {
  const input = resultInput.parse(raw)
  const start = db.select().from(GameGenTurnStart).where(and(
    eq(GameGenTurnStart.turn_id, input.turnId),
    eq(GameGenTurnStart.start_request_id, input.startRequestId),
    eq(GameGenTurnStart.plan_hash, input.planHash),
  )).get()
  if (!start) throw new GameGenTurnConflict()
  verifyBoundSession(db, input.dbBinding, start.upstream_session_id as SessionID)
  if (resultSuffix.length !== input.resultBytes) throw new GameGenTurnConflict()
  const suffix = Buffer.from(resultSuffix)
  if (sha(suffix) !== input.resultHash) throw new GameGenTurnConflict()
  const parsed = resultDocument.parse(JSON.parse(decoder.decode(suffix)))
  const canonicalResult = canonical(parsed)
  if (canonicalResult !== decoder.decode(suffix)) throw new GameGenTurnConflict()
  const computed = "sha256:" + createHash("sha256").update(canonicalResult).digest("hex")
  if (computed !== input.resultHash) throw new GameGenTurnConflict()
  // 网络结果已在宿主 broker 持久化；worker 只通过窄 LanguageModelV3 流接口消费同一文本。
  const generated = await new GameGenTurnLanguageModel(parsed.proposalJson).doStream({
    prompt: [{ role: "user", content: start.user_text }],
  })
  let generatedText = ""
  for await (const part of generated.stream) {
    if (part.type === "text-delta") generatedText += part.delta
  }
  if (generatedText !== parsed.proposalJson) throw new GameGenTurnConflict()
  return { input, start, parsed, generatedText }
}

export function persistTurnResult(tx: Transaction, prepared: PreparedTurnResult, requestHash: string) {
  const { input, start, parsed, generatedText } = prepared
  if (generatedText !== parsed.proposalJson) throw new GameGenTurnConflict()
  const existing = tx.select().from(GameGenTurnResult).where(eq(GameGenTurnResult.turn_id, input.turnId)).get()
  if (existing) {
    if (existing.start_request_id !== input.startRequestId || existing.plan_hash !== input.planHash
      || existing.model_call_id !== start.model_call_id || existing.input_hash !== start.input_hash
      || existing.result_hash !== input.resultHash || existing.result_json !== parsed.proposalJson
    ) throw new GameGenTurnConflict()
    readResult(tx, start, existing)
    return { outcome: "existing" as const, receipt: resultReceipt(existing, start) }
  }
  const now = Date.now()
  const assistantID = Identifier.ascending("message") as MessageID
  const partID = Identifier.ascending("part") as PartID
  const assistantData = {
    role: "assistant" as const,
    time: { created: now, completed: now },
    parentID: start.user_message_id,
    modelID: "android-turn",
    providerID: "gamegen",
    mode: "build",
    agent: "gamegen",
    path: { cwd: "/gamegen-opencode/" + input.dbBinding.serviceStoreId, root: "/gamegen-opencode/" + input.dbBinding.serviceStoreId },
    cost: 0,
    tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
    finish: "stop",
  }
  insertMessageRow(tx, {
    id: assistantID, sessionID: start.upstream_session_id, time_created: now, data: assistantData,
  })
  insertPartRow(tx, {
    id: partID, messageID: assistantID, sessionID: start.upstream_session_id,
    time_created: now, data: { type: "text", text: parsed.proposalJson },
  })
  const row: ResultRow = {
    turn_id: input.turnId,
    start_request_id: input.startRequestId,
    plan_hash: input.planHash,
    model_call_id: start.model_call_id,
    input_hash: start.input_hash,
    assistant_message_id: assistantID,
    result_hash: input.resultHash,
    result_json: parsed.proposalJson,
    worker_request_hash: requestHash,
    completed_at: now,
  }
  const inserted = tx.insert(GameGenTurnResult).values(row).run()
  if (inserted.changes !== 1) throw new GameGenTurnConflict()
  return { outcome: "written" as const, receipt: resultReceipt(row, start) }
}

const decoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true })

export function inspectTurn(tx: Transaction, raw: unknown) {
  const input = inspectInput.parse(raw)
  const start = tx.select().from(GameGenTurnStart).where(and(
    eq(GameGenTurnStart.turn_id, input.turnId),
    eq(GameGenTurnStart.start_request_id, input.startRequestId),
    eq(GameGenTurnStart.plan_hash, input.planHash),
  )).get()
  if (!start) {
    const orphan = tx.select().from(GameGenTurnResult).where(eq(GameGenTurnResult.turn_id, input.turnId)).get()
    if (orphan) throw new GameGenTurnConflict()
    return { start: null, completion: null }
  }
  verifyBoundSession(tx, input.dbBinding, start.upstream_session_id as SessionID)
  readUser(tx, start)
  const completion = tx.select().from(GameGenTurnResult).where(eq(GameGenTurnResult.turn_id, input.turnId)).get()
  if (!completion) return { start: startReceipt(start), completion: null }
  readResult(tx, start, completion)
  return { start: startReceipt(start), completion: resultReceipt(completion, start) }
}
