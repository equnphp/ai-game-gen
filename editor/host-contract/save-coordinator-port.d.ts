/** 受限数据合同；公开ID不是授权，不公开Core consumer/token/路径。 */
export type UUID = string;
export type Revision = string;
export type Purpose = 'preview' | 'game_export' | 'project_writer' | 'lan' | 'archive';
export interface SnapshotRef { projectId: UUID; branchId: UUID; snapshotId: UUID; headRevision: Revision; manifestHash: string; schemaCatalogHash: string; }
export type DraftChoice =
 | { mode: 'committed'; draftSetId: UUID; draftGeneration: string; commitRequestIds: UUID[] }
 | { mode: 'saved_only'; draftSetId: UUID; draftGeneration: string; excludedDraftIds: UUID[]; confirmationId: UUID };
export type ErrorCode = 'INVALID_MESSAGE' | 'UNSUPPORTED_PROTOCOL' | 'UNSUPPORTED_METHOD' | 'STORE_CHANGED' | 'SESSION_REQUIRED' | 'SESSION_CHANGED' | 'CORE_PROTOCOL_UNSUPPORTED' | 'REVISION_CONFLICT' | 'DRAFT_EVIDENCE_INVALID' | 'IDEMPOTENCY_CONFLICT' | 'HANDOFF_CONFLICT' | 'NOT_FOUND' | 'TOO_LATE' | 'NEEDS_PROJECT' | 'LEGACY_CONTEXT_MISSING' | 'QUEUE_FULL' | 'LIMIT_EXCEEDED' | 'JOURNAL_UNAVAILABLE' | 'TIMEOUT' | 'CORE_FAILURE' | 'INTERNAL_ERROR';
export interface SaveError { code: ErrorCode; messageKey: string; retryable: boolean; outcome: 'not_submitted' | 'submitted_unknown' | 'known_failure'; handoffId: UUID | null; storeId: UUID | null; coreCode: string | null; }
export interface Handoff {
 handoffId: UUID; origin: 'rpc1' | 'legacy_internal'; originRequestId: UUID | null; projectId: UUID; branchId: UUID; expectedRevision: Revision | null; purpose: Purpose | null; label: string | null; draftChoice: DraftChoice | null;
 state: 'CAPTURING' | 'CAPTURED' | 'ARTIFACT_RETAINING' | 'HANDED_OFF' | 'CANCEL_PENDING' | 'CANCELLED' | 'FAILED' | 'NEEDS_PROJECT' | 'UNKNOWN';
 snapshot: SnapshotRef | null; retention: 'not_created' | 'capture_pending' | 'capture_active' | 'artifact_retaining' | 'artifact_active' | 'release_pending' | 'released' | 'unknown';
 artifactRequestId: UUID | null; artifactJobId: UUID | null; recovery: 'none' | 'awaiting_project' | 'reconcile_capture' | 'refresh_owner' | 'reconcile_retain' | 'reconcile_release' | 'legacy_context_missing' | 'blocked';
 cancelRequested: boolean; createdOrdinal: string; lastError: { code: string; messageKey: string } | null;
}
export interface SaveParams {
 'save.describe': Record<string, never>;
 'save.capture': { expectedStoreId: UUID; projectId: UUID; branchId: UUID; expectedRevision: Revision; purpose: Purpose; label: string; draftChoice: DraftChoice };
 'save.handoff.read': { expectedStoreId: UUID; handoffId: UUID };
 'save.handoff.list': { expectedStoreId: UUID; projectId: UUID | null; afterOrdinal: string; limit: number };
 'save.request.lookup': { expectedStoreId: UUID; targetRequestId: UUID };
 'save.handoff.cancel': { expectedStoreId: UUID; handoffId: UUID };
 'save.handoff.recover': { expectedStoreId: UUID; handoffId: UUID };
}
export type Method = keyof SaveParams;
export type SaveRequest<M extends Method = Method> = M extends Method ? { protocolVersion: '1.0'; requestId: UUID; method: M; params: SaveParams[M] } : never;
export type CommandMethod = 'save.capture' | 'save.handoff.cancel' | 'save.handoff.recover';
export type Failure = { protocolVersion: '1.0'; requestId: UUID; ok: false; error: SaveError };
export interface SaveData {
 'save.describe': { storeId: UUID; serviceInstanceId: UUID; coreProtocolRequired: '1.1'; methods: Method[]; limits: { maxLivePerBinding: 16; maxLivePerPrincipal: 64; maxPendingCalls: 16; commandWaitMs: 15000; maxCaptureRecords: 10000 } };
 'save.capture': { handoffId: UUID; snapshot: SnapshotRef };
 'save.handoff.read': Handoff;
 'save.handoff.list': { items: Handoff[]; nextAfterOrdinal: string; pageComplete: boolean };
 'save.request.lookup':
  | { found: false; targetRequestId: UUID }
  | { found: true; targetRequestId: UUID; method: CommandMethod; status: 'pending' | 'unknown'; handoffId: UUID }
  | { found: true; targetRequestId: UUID; method: CommandMethod; status: 'succeeded' | 'failed'; handoffId: UUID; originalReply: SaveReply<CommandMethod> };
 'save.handoff.cancel': Handoff;
 'save.handoff.recover': Handoff;
}
export type SaveReply<M extends Method = Method> = M extends Method ? { protocolVersion: '1.0'; requestId: UUID; ok: true; data: SaveData[M] } | Failure : never;
export interface SaveCoordinatorPort {
 /** capture/cancel/recover原requestId耐久幂等；超时只查原ID，禁止猜测换请求。 */
 invoke<M extends Method>(request: SaveRequest<M>): Promise<SaveReply<M>>;
}
