import { createHash } from "node:crypto"
import { eq } from "drizzle-orm/sql/expressions/conditions"
import z from "zod"
import type { Database } from "../storage/db"
import type { ProjectID } from "../project/schema"
import type { SessionID } from "./schema"
import { ProjectTable } from "../project/project.sql"
import { CreatedV1, draft, projectSessionCreated, type Info } from "./created-core"
import { GameGenOfflineCreate, GameGenOfflineStore } from "./gamegen-offline.sql"
import { SessionTable } from "./session.sql"

const uuid = z.string().regex(/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/)
const atom = z.string().regex(/^[a-z0-9][a-z0-9._-]{0,63}$/)
export const identity = z.strictObject({
  localPrincipalId: uuid,
  projectId: uuid,
  serviceStoreId: uuid,
  componentId: atom,
  generation: atom,
  runtimeBuild: z.string().regex(/^[a-zA-Z0-9][a-zA-Z0-9._-]{0,127}$/),
})
export const create = z.strictObject({ binding: identity, requestId: uuid, localSessionId: uuid })
export const lookup = z.strictObject({ binding: identity, targetRequestId: uuid, localSessionId: uuid })
type Identity = z.infer<typeof identity>
type Transaction = Database.TxOrDb

export class GameGenOfflineConflict extends Error {
  constructor() { super("OPENCODE_IPC_CONFLICT") }
}

export function stableBinding(binding: Identity) {
  return JSON.stringify([
    "gg-opencode-android-store/1", binding.localPrincipalId, binding.projectId, binding.serviceStoreId,
    binding.componentId, binding.generation, binding.runtimeBuild,
  ])
}

export function requestHash(anchor: string, requestId: string, localSessionId: string) {
  return "sha256:" + createHash("sha256").update(JSON.stringify([anchor, requestId, localSessionId])).digest("hex")
}

export function checkStore(tx: Transaction, binding: string, allowInsert: boolean) {
  const row = tx.select().from(GameGenOfflineStore).where(eq(GameGenOfflineStore.singleton, 1)).get()
  if (row && row.binding !== binding) throw new GameGenOfflineConflict()
  if (row || !allowInsert) return Boolean(row)
  if (tx.insert(GameGenOfflineStore).values({ singleton: 1, binding }).run().changes !== 1) {
    throw new Error("OPENCODE_IPC_UNAVAILABLE")
  }
  return true
}

function receipt(tx: Transaction, requestId: string) {
  return tx.select({
    localSessionId: GameGenOfflineCreate.local_session_id,
    upstreamSessionId: SessionTable.id,
    requestSha256: GameGenOfflineCreate.request_sha256,
    projectID: SessionTable.project_id,
  }).from(GameGenOfflineCreate)
    .leftJoin(SessionTable, eq(SessionTable.id, GameGenOfflineCreate.upstream_session_id))
    .where(eq(GameGenOfflineCreate.request_id, requestId)).get()
}

// 只在已经执行固定迁移的权威空槽内初始化，虚拟路径不对应实际目录。
export function initialize(tx: Transaction, raw: unknown) {
  const binding = identity.parse(raw)
  if (checkStore(tx, stableBinding(binding), false) || tx.select().from(ProjectTable).limit(1).get()) {
    throw new GameGenOfflineConflict()
  }
  checkStore(tx, stableBinding(binding), true)
  const result = tx.insert(ProjectTable).values({
    id: binding.projectId as ProjectID,
    worktree: virtualRoot(binding),
    sandboxes: [],
  }).run()
  if (result.changes !== 1) throw new Error("OPENCODE_IPC_UNAVAILABLE")
}

function virtualRoot(binding: Identity) {
  return "/gamegen-opencode/" + binding.serviceStoreId
}

export function boundProject(tx: Transaction, binding: Identity): ProjectID {
  if (!checkStore(tx, stableBinding(binding), false)) throw new Error("OPENCODE_IPC_UNAVAILABLE")
  const project = tx.select().from(ProjectTable).where(eq(ProjectTable.id, binding.projectId as ProjectID)).get()
  if (!project || project.worktree !== virtualRoot(binding) || project.sandboxes.length !== 0) {
    throw new GameGenOfflineConflict()
  }
  return project.id
}

// 调用方持有物理 IMMEDIATE 事务，投影写入和原请求映射使用同一 tx。
export function persistCreate(
  tx: Transaction, raw: unknown, projectID: ProjectID, make: () => Info,
  project: (info: Info) => void,
) {
  const { binding, requestId, localSessionId } = create.parse(raw)
  const anchor = stableBinding(binding)
  const digest = requestHash(anchor, requestId, localSessionId)
  if (!checkStore(tx, anchor, false)) throw new Error("OPENCODE_IPC_UNAVAILABLE")
  const old = receipt(tx, requestId)
  if (old) {
    if (old.requestSha256 !== digest || old.localSessionId !== localSessionId) throw new GameGenOfflineConflict()
    if (!old.upstreamSessionId || old.projectID !== projectID) throw new Error("OPENCODE_IPC_UNAVAILABLE")
    return { localSessionId, upstreamSessionId: old.upstreamSessionId, outcome: "existing" as const }
  }
  const occupied = tx.select({ requestId: GameGenOfflineCreate.request_id })
    .from(GameGenOfflineCreate).where(eq(GameGenOfflineCreate.local_session_id, localSessionId)).get()
  if (occupied) throw new GameGenOfflineConflict()
  const info = make()
  if (info.projectID !== projectID) throw new GameGenOfflineConflict()
  project(info)
  const result = tx.insert(GameGenOfflineCreate).values({
    request_id: requestId, local_session_id: localSessionId,
    upstream_session_id: info.id, request_sha256: digest,
  }).run()
  if (result.changes !== 1) throw new Error("OPENCODE_IPC_UNAVAILABLE")
  return { localSessionId, upstreamSessionId: info.id, outcome: "created" as const }
}

export function createOffline(tx: Transaction, raw: unknown) {
  const input = create.parse(raw)
  const projectID = boundProject(tx, input.binding)
  return persistCreate(tx, input, projectID, () => draft("1.3.14", projectID, {
    directory: virtualRoot(input.binding),
    permission: [{ permission: "*", pattern: "*", action: "deny" }],
  }), (info) => {
    const event = CreatedV1.schema.parse({ sessionID: info.id, info })
    if (event.sessionID !== event.info.id || event.info.projectID !== projectID) throw new GameGenOfflineConflict()
    projectSessionCreated(tx, event)
  })
}

export function offlineStatus(tx: Transaction, raw: unknown, projectID?: ProjectID) {
  const { binding, targetRequestId, localSessionId } = lookup.parse(raw)
  const anchor = stableBinding(binding)
  const known = checkStore(tx, anchor, false) ? receipt(tx, targetRequestId) : undefined
  if (
    known?.localSessionId === localSessionId && known.upstreamSessionId &&
    known.projectID === (projectID ?? binding.projectId) &&
    known.requestSha256 === requestHash(anchor, targetRequestId, localSessionId)
  ) {
    return {
      targetRequestId, status: "known" as const, localSessionId,
      upstreamSessionId: known.upstreamSessionId, originalRequestHash: known.requestSha256,
    }
  }
  return {
    targetRequestId, status: "needs_confirmation" as const, localSessionId,
    upstreamSessionId: null, originalRequestHash: null,
  }
}

export function verifyBoundSession(tx: Transaction, binding: Identity, id: SessionID) {
  const project = boundProject(tx, binding)
  const row = tx.select({
    projectID: SessionTable.project_id,
    requestID: GameGenOfflineCreate.request_id,
    requestHash: GameGenOfflineCreate.request_sha256,
    localID: GameGenOfflineCreate.local_session_id,
  }).from(SessionTable)
    .innerJoin(GameGenOfflineCreate, eq(GameGenOfflineCreate.upstream_session_id, SessionTable.id))
    .where(eq(SessionTable.id, id)).get()
  if (!row || row.projectID !== project
    || row.requestHash !== requestHash(stableBinding(binding), row.requestID, row.localID)
  ) {
    throw new Error("OPENCODE_IPC_NOT_FOUND")
  }
}
