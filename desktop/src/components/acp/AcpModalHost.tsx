import { Suspense, useEffect, useRef } from 'react'
import { registerAcpCommands, useAcpModalStore } from '../../stores/acpModalStore'
import { LazyHandoffDispatchModal } from '../workbench/lazyChunks'
import { ApprovalModal } from './ApprovalModal'
import { ElicitationModal } from './ElicitationModal'

interface Props {
  projectId: string | null
  worktreeId: string | null
}

export function AcpModalHost({ projectId, worktreeId }: Props) {
  const promptQueue = useAcpModalStore((s) => s.promptQueue)
  const submittingKey = useAcpModalStore((s) => s.submittingKey)
  const error = useAcpModalStore((s) => s.error)
  const handoffModalOpen = useAcpModalStore((s) => s.handoffModalOpen)
  const replyToPrompt = useAcpModalStore((s) => s.replyToPrompt)
  const closeHandoffModal = useAcpModalStore((s) => s.closeHandoffModal)
  const startListening = useAcpModalStore((s) => s.startListening)

  const ctxRef = useRef({ projectId, worktreeId })
  ctxRef.current = { projectId, worktreeId }

  useEffect(() => {
    const stopListening = startListening()
    const unregisterCmds = registerAcpCommands(() => ctxRef.current)
    return () => {
      stopListening()
      unregisterCmds()
    }
  }, [startListening])

  const activePrompt = promptQueue[0] ?? null

  if (activePrompt) {
    const submitting = submittingKey === activePrompt.key
    if (activePrompt.record.kind === 'elicitation') {
      return (
        <ElicitationModal
          key={activePrompt.key}
          item={activePrompt}
          queueLength={promptQueue.length}
          submitting={submitting}
          error={error}
          onSubmit={(formValues) => {
            void replyToPrompt(activePrompt, { formValues })
          }}
          onDeny={() => {
            void replyToPrompt(activePrompt, { decision: 'deny' })
          }}
        />
      )
    }

    return (
      <ApprovalModal
        key={activePrompt.key}
        item={activePrompt}
        queueLength={promptQueue.length}
        submitting={submitting}
        error={error}
        onDecision={(decision) => {
          void replyToPrompt(activePrompt, { decision })
        }}
      />
    )
  }

  if (handoffModalOpen) {
    return (
      <Suspense fallback={null}>
        <LazyHandoffDispatchModal
          projectId={projectId}
          worktreeId={worktreeId}
          onClose={closeHandoffModal}
        />
      </Suspense>
    )
  }

  return null
}
