/** 独立恢复端口；不属于Artifact12，不扩Host或SnapshotRef。 */
export type UUID = string;
export type ResumeTicket = { jobId: UUID; requestId: UUID; state: 'QUEUED'; kind: 'compile' };
export type Reason = 'RESTART_INTERRUPTED_PURE_COMPILE' | 'PROJECT_REOPEN_REQUIRED' | 'SOURCE_BINDING_MISMATCH' | 'COMPONENT_SET_MISSING' | 'COMPONENT_SET_MISMATCH' | 'PLAN_INPUT_MISMATCH' | 'PREPARE_AGAIN' | 'JOB_TERMINAL' | 'JOB_RUNNING' | 'EXTERNAL_EFFECTS_PRESENT' | 'NON_PURE_STAGE' | 'CANCEL_REQUESTED' | 'RECONCILIATION_REQUIRED' | 'SNAPSHOT_UNAVAILABLE' | 'LEGACY_CONTEXT_MISSING';
interface InspectionBase { storeId: UUID; serviceInstanceId: UUID; policyVersion: 'gg-artifact-pure-recovery-1'; jobId: UUID; reasonCodes: Reason[]; }
export type Inspection = InspectionBase & (
 | { status: 'eligible'; resumeAllowed: true; planId: UUID; planHash: string; pauseId: UUID; requiresProjectReopen: false }
 | { status: 'awaiting_project' | 'blocked' | 'reconciling' | 'not_started' | 'not_paused' | 'terminal'; resumeAllowed: false; planId: UUID | null; planHash: string | null; pauseId: UUID | null; requiresProjectReopen: boolean }
);
export interface RecoveryError {
 code: 'INVALID_MESSAGE' | 'UNSUPPORTED_PROTOCOL' | 'UNSUPPORTED_METHOD' | 'RECOVERY_UNAVAILABLE' | 'STORE_CHANGED' | 'NOT_FOUND' | 'NOT_RECOVERABLE' | 'PAUSE_STALE' | 'IDEMPOTENCY_CONFLICT' | 'SESSION_REQUIRED' | 'SESSION_CHANGED' | 'PLAN_STALE' | 'PROFILE_UNAVAILABLE' | 'SNAPSHOT_UNAVAILABLE' | 'QUEUE_FULL' | 'LIMIT_EXCEEDED' | 'JOURNAL_UNAVAILABLE' | 'TIMEOUT' | 'INTERNAL_ERROR';
 messageKey: string; retryable: boolean; outcome: 'not_submitted' | 'submitted_unknown' | 'known_failure'; jobId: UUID | null; pauseId: UUID | null;
}
export type Failure = { protocolVersion: '1.0'; requestId: UUID; ok: false; error: RecoveryError };
export type ResumeReply = { protocolVersion: '1.0'; requestId: UUID; ok: true; data: ResumeTicket } | Failure;
export interface RecoveryMethodMap {
 'artifact.recovery.inspect': { params: { jobId: UUID }; data: Inspection };
 'artifact.recovery.resume': { params: { expectedStoreId: UUID; jobId: UUID; expectedPauseId: UUID; planId: UUID; planHash: string }; data: ResumeTicket };
 'artifact.recovery.request.lookup': { params: { expectedStoreId: UUID; targetRequestId: UUID }; data:
  | { found: false; targetRequestId: UUID }
  | { found: true; targetRequestId: UUID; status: 'pending' | 'unknown'; jobId: UUID; pauseId: UUID }
  | { found: true; targetRequestId: UUID; status: 'succeeded' | 'failed'; jobId: UUID; pauseId: UUID; originalReply: ResumeReply } };
}
export type Method = keyof RecoveryMethodMap;
export type Request<M extends Method = Method> = M extends Method ? { protocolVersion: '1.0'; requestId: UUID; method: M; params: RecoveryMethodMap[M]['params'] } : never;
export type Reply<M extends Method = Method> = M extends Method ? { protocolVersion: '1.0'; requestId: UUID; ok: true; data: RecoveryMethodMap[M]['data'] } | Failure : never;
export interface ArtifactRecoveryPort {
 /** 新requestId+当前pause显式继续；同ID重试只回原接受事实，查看实时状态走Artifact.read。 */
 invoke<M extends Method>(request: Request<M>): Promise<Reply<M>>;
}
