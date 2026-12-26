import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import { installTsImportHooks } from './_ts-loader.mjs'

installTsImportHooks()

const { applyAcpEventToView, isNoiseCopilotSession, normalizeToolStatus, reduceJournalToView } =
  await import('../src/stores/sessionStore.ts')
const { canonicalPromptKey, useAcpModalStore } = await import('../src/stores/acpModalStore.ts')

describe('sessionStore pure reducers', () => {
  it('reduces journal history with user prompts, streaming deltas, tools, child agents, usage, and compaction', () => {
    const events = [
      {
        seq: 1,
        session_id: 's-1',
        epoch: 1,
        turn_id: 't-1',
        event_type: 'user.prompt',
        payload: { text: 'Fix the build' },
        created_at: 1000,
      },
      {
        seq: 2,
        session_id: 's-1',
        epoch: 1,
        turn_id: 't-1',
        event_type: 'acp.event',
        payload: { type: 'session_ready', native_session_id: 'native-42' },
        created_at: 1005,
      },
      {
        seq: 3,
        session_id: 's-1',
        epoch: 1,
        turn_id: 't-1',
        event_type: 'acp.event',
        payload: { type: 'thinking_delta', text: 'Inspecting ' },
        created_at: 1010,
      },
      {
        seq: 4,
        session_id: 's-1',
        epoch: 1,
        turn_id: 't-1',
        event_type: 'acp.event',
        payload: { type: 'text_delta', text: 'Hello ' },
        created_at: 1020,
      },
      {
        seq: 5,
        session_id: 's-1',
        epoch: 1,
        turn_id: 't-1',
        event_type: 'acp.event',
        payload: { type: 'text_delta', text: 'world!' },
        created_at: 1030,
      },
      {
        seq: 6,
        session_id: 's-1',
        epoch: 1,
        turn_id: 't-1',
        event_type: 'acp.event',
        payload: {
          type: 'tool_update',
          call_id: 'call-1',
          name: 'run_command',
          status: 'in_progress',
          child_agent_id: null,
          input: { cmd: 'cargo test' },
        },
        created_at: 1040,
      },
      {
        seq: 7,
        session_id: 's-1',
        epoch: 1,
        turn_id: 't-1',
        event_type: 'acp.event',
        payload: {
          type: 'tool_update',
          call_id: 'call-1',
          name: 'run_command',
          status: 'succeeded',
          child_agent_id: null,
          output: 'ok',
        },
        created_at: 1050,
      },
      {
        seq: 8,
        session_id: 's-1',
        epoch: 1,
        turn_id: 't-1',
        event_type: 'acp.event',
        payload: {
          type: 'child_session_event',
          child_id: 'child-9',
          kind: 'artifact',
          path: 'plan.md',
          summary: 'Updated plan',
        },
        created_at: 1060,
      },
      {
        seq: 9,
        session_id: 's-1',
        epoch: 1,
        turn_id: 't-1',
        event_type: 'acp.event',
        payload: {
          type: 'usage_update',
          usage: {
            used_tokens: 12000,
            context_window: 200000,
            cache_read_tokens: 9000,
            cache_write_tokens: 1000,
            auto_compact_at_tokens: 160000,
            cache_ttl_ms: 300000,
          },
        },
        created_at: 1070,
      },
      {
        seq: 10,
        session_id: 's-1',
        epoch: 2,
        turn_id: 't-1',
        event_type: 'acp.event',
        payload: {
          type: 'compaction_state',
          phase: 'completed',
          deadline_at_ms: null,
          context_epoch: 2,
        },
        created_at: 1080,
      },
    ]

    const view = reduceJournalToView(events)
    assert.equal(view.lastSeq, 10)
    assert.equal(view.nativeSessionId, 'native-42')
    assert.equal(view.turns.length, 2)
    assert.equal(view.turns[0].role, 'user')
    assert.equal(view.turns[0].text, 'Fix the build')

    const assistant = view.turns[1]
    assert.equal(assistant.role, 'assistant')
    assert.equal(assistant.streaming, false)
    assert.equal(assistant.thinking, 'Inspecting ')
    assert.equal(assistant.text, 'Hello world!')
    assert.equal(assistant.tools.length, 1)
    assert.equal(assistant.tools[0].status, 'completed')
    assert.deepEqual(assistant.tools[0].input, { cmd: 'cargo test' })
    assert.equal(assistant.tools[0].output, 'ok')
    assert.equal(assistant.childAgents.length, 1)
    assert.equal(assistant.childAgents[0].childId, 'child-9')
    assert.equal(assistant.childAgents[0].steps.length, 1)

    assert.equal(view.usage?.used_tokens, 12000)
    assert.equal(view.compaction.phase, 'completed')
    assert.equal(view.compaction.contextEpoch, 2)

    // Live applyAcpEventToView increments seq and finalizes on session_exit
    const next = applyAcpEventToView(
      view,
      { type: 'session_exit', reason: 'eof' },
      { seq: 11, epoch: 2, turnId: 't-1', timestamp: 1090 },
    )
    assert.equal(next.lastSeq, 11)
    assert.equal(next.exitedReason, 'eof')
    assert.equal(next.turns[next.turns.length - 1].role, 'system')
    assert.match(next.turns[next.turns.length - 1].text, /Session exited: eof/)

    assert.equal(normalizeToolStatus('rejected'), 'denied')
    assert.equal(normalizeToolStatus('error'), 'failed')
    assert.equal(normalizeToolStatus('running'), 'running')
  })

  it('preserves descriptive tool names across titleless/generic deltas, tracks segments, and parses plan updates', () => {
    const events = [
      {
        seq: 1,
        session_id: 's-2',
        epoch: 1,
        turn_id: 't-1',
        event_type: 'user.prompt',
        payload: { text: 'Run prep script' },
        created_at: 1000,
      },
      {
        seq: 2,
        session_id: 's-2',
        epoch: 1,
        turn_id: 't-1',
        event_type: 'acp.event',
        payload: {
          type: 'plan_update',
          entries: [
            { content: 'Clean source files', status: 'completed' },
            { content: 'Generate bibles', status: 'in_progress' },
          ],
        },
        created_at: 1010,
      },
      {
        seq: 3,
        session_id: 's-2',
        epoch: 1,
        turn_id: 't-1',
        event_type: 'acp.event',
        payload: { type: 'text_delta', text: 'Starting prep.' },
        created_at: 1020,
      },
      {
        seq: 4,
        session_id: 's-2',
        epoch: 1,
        turn_id: 't-1',
        event_type: 'acp.event',
        payload: {
          type: 'tool_update',
          call_id: 'tc-1',
          name: 'python prepare_sources.py',
          kind: 'execute',
          status: 'in_progress',
          child_agent_id: null,
          locations: [{ path: 'world_models/prepare_sources.py', line: 12 }],
        },
        created_at: 1030,
      },
      {
        seq: 5,
        session_id: 's-2',
        epoch: 1,
        turn_id: 't-1',
        event_type: 'acp.event',
        payload: {
          type: 'tool_update',
          call_id: 'tc-1',
          name: '',
          status: 'failed',
          child_agent_id: null,
          output: 'AssertionError: line 12',
        },
        created_at: 2530,
      },
      {
        seq: 6,
        session_id: 's-2',
        epoch: 1,
        turn_id: 't-1',
        event_type: 'acp.event',
        payload: {
          type: 'tool_update',
          call_id: 'tc-1',
          name: 'tool',
          status: 'completed',
          child_agent_id: null,
        },
        created_at: 3000,
      },
      {
        seq: 7,
        session_id: 's-2',
        epoch: 1,
        turn_id: 't-1',
        event_type: 'acp.event',
        payload: { type: 'text_delta', text: 'Done!' },
        created_at: 3100,
      },
    ]

    const view = reduceJournalToView(events)
    assert.equal(view.plan.length, 2)
    assert.equal(view.plan[0].status, 'completed')
    assert.equal(view.plan[1].status, 'in_progress')

    const assistant = view.turns[1]
    assert.equal(assistant.tools.length, 1)
    assert.equal(assistant.tools[0].name, 'python prepare_sources.py')
    assert.equal(assistant.tools[0].kind, 'execute')
    assert.equal(assistant.tools[0].status, 'completed')
    assert.equal(assistant.tools[0].output, 'AssertionError: line 12')
    assert.deepEqual(assistant.tools[0].locations, [{ path: 'world_models/prepare_sources.py', line: 12 }])
    assert.deepEqual(assistant.segments, [
      { kind: 'text', text: 'Starting prep.' },
      { kind: 'tool', callId: 'tc-1' },
      { kind: 'text', text: 'Done!' },
    ])
  })

  it('settles dangling running tools when loading history or starting a new turn', () => {
    const events = [
      {
        seq: 1,
        session_id: 's-3',
        epoch: 1,
        turn_id: 't-1',
        event_type: 'user.prompt',
        payload: { text: 'Synthesize slices' },
        created_at: 10_000,
      },
      {
        seq: 2,
        session_id: 's-3',
        epoch: 1,
        turn_id: 't-1',
        event_type: 'acp.event',
        payload: {
          type: 'tool_update',
          call_id: 'orphan-1',
          name: 'Synthesize ZJ nobility chars part 1',
          status: 'in_progress',
          child_agent_id: null,
        },
        created_at: 11_000,
      },
      {
        seq: 3,
        session_id: 's-3',
        epoch: 1,
        turn_id: 't-1',
        event_type: 'acp.event',
        payload: { type: 'text_delta', text: 'Completed wave 1.' },
        created_at: 25_000,
      },
    ]

    const view = reduceJournalToView(events)
    const assistant = view.turns[1]
    assert.equal(assistant.streaming, false)
    assert.equal(assistant.tools.length, 1)
    assert.equal(assistant.tools[0].status, 'completed')
    assert.equal(assistant.tools[0].updatedAt, 11_000)

    // Live session_exit also settles any in-flight tools to denied instead of leaving them running
    const runningLive = applyAcpEventToView(
      view,
      {
        type: 'tool_update',
        call_id: 'live-2',
        name: 'long command',
        status: 'running',
        child_agent_id: null,
      },
      { seq: 4, epoch: 1, turnId: 't-2', timestamp: 30_000 },
    )
    const exited = applyAcpEventToView(
      runningLive,
      { type: 'session_exit', reason: 'closed' },
      { seq: 5, epoch: 1, turnId: 't-2', timestamp: 35_000 },
    )
    const exitedAssistant = exited.turns.find((t) => t.turnId === 't-2' && t.role === 'assistant')
    const exitedTool = exitedAssistant?.tools.find((t) => t.callId === 'live-2')
    assert.equal(exitedTool?.status, 'denied')
  })

  it('folds incremental CLI tail deltas and live native_user_prompt events in O(N) while backfilling turnId', () => {
    const baseEvents = [
      {
        seq: 1,
        session_id: 's-4',
        epoch: 1,
        turn_id: 'i-1',
        event_type: 'user.prompt',
        payload: { text: 'Initial prompt' },
        created_at: 1000,
      },
      {
        seq: 2,
        session_id: 's-4',
        epoch: 1,
        turn_id: null,
        event_type: 'acp.event',
        payload: {
          type: 'tool_update',
          call_id: 't1',
          name: 'edit main.rs',
          status: 'completed',
          child_agent_id: null,
        },
        created_at: 1100,
      },
      {
        seq: 3,
        session_id: 's-4',
        epoch: 1,
        turn_id: 'i-1',
        event_type: 'acp.event',
        payload: { type: 'text_delta', text: 'Done!' },
        created_at: 1200,
      },
    ]

    const base = reduceJournalToView(baseEvents)
    assert.equal(base.turns.length, 2)
    // Backfilled turnId onto assistant turn that started with a turnId: null tool
    assert.equal(base.turns[1].turnId, 'i-1')

    // Incremental tail fold from since_seq: 3
    const tail = reduceJournalToView(
      [
        {
          seq: 4,
          session_id: 's-4',
          epoch: 1,
          turn_id: 'i-2',
          event_type: 'user.prompt',
          payload: { text: 'CLI follow-up', source: 'copilot_cli' },
          created_at: 2000,
        },
        {
          seq: 5,
          session_id: 's-4',
          epoch: 1,
          turn_id: 'i-2',
          event_type: 'acp.event',
          payload: { type: 'text_delta', text: 'CLI reply' },
          created_at: 2100,
        },
      ],
      null,
      base,
    )
    assert.equal(tail.turns.length, 4)
    assert.equal(tail.turns[2].text, 'CLI follow-up')
    assert.equal(tail.turns[3].text, 'CLI reply')
    assert.equal(tail.lastSeq, 5)

    // Live observer push via native_user_prompt
    const live = applyAcpEventToView(
      tail,
      { type: 'native_user_prompt', text: 'Live docked CLI prompt', created_at: 3000 },
      { seq: 6, epoch: 1, turnId: 'i-3', timestamp: 3000 },
    )
    assert.equal(live.turns.length, 5)
    assert.equal(live.turns[4].role, 'user')
    assert.equal(live.turns[4].text, 'Live docked CLI prompt')
  })
})

describe('acpModalStore FIFO prompt queue', () => {
  it('enqueues in FIFO order, deduplicates by canonical key, and pops replied prompts', async () => {
    const prevWindow = globalThis.window
    const rpcCalls = []
    let failNext = false
    globalThis.window = {
      orca: {
        rpc: async (method, params = {}) => {
          rpcCalls.push({ method, params })
          if (failNext) {
            failNext = false
            throw new Error('RPC -32004: session not live')
          }
          return { replied: true }
        },
        onEvent: () => () => {},
      },
    }

    try {
      useAcpModalStore.setState({
        promptQueue: [],
        submittingKey: null,
        error: null,
      })

      const p1 = {
        session_id: 's-1',
        request_id: 101,
        kind: 'permission',
        method: 'session/request_permission',
        params: { command: 'rm -rf tmp' },
        created_at: 100,
      }
      const p2 = {
        session_id: 's-1',
        request_id: 'req-2',
        kind: 'elicitation',
        method: 'session/elicit',
        params: { question: 'Choose env' },
        created_at: 200,
      }

      const store = useAcpModalStore.getState()
      store.enqueuePrompt(p1)
      store.enqueuePrompt(p1) // duplicate ignored
      store.enqueuePrompt(p2)

      assert.equal(canonicalPromptKey('s-1', 101), 's-1::101')
      assert.equal(useAcpModalStore.getState().promptQueue.length, 2)
      assert.equal(useAcpModalStore.getState().promptQueue[0].key, 's-1::101')
      assert.equal(useAcpModalStore.getState().promptQueue[1].key, 's-1::req-2')

      // Failed reply keeps item at head and records error
      failNext = true
      const head = useAcpModalStore.getState().promptQueue[0]
      const failedOk = await store.replyToPrompt(head, { decision: 'allow_once' })
      assert.equal(failedOk, false)
      assert.equal(useAcpModalStore.getState().promptQueue.length, 2)
      assert.match(useAcpModalStore.getState().error ?? '', /session not live/)

      // Successful reply pops head and advances FIFO queue to p2
      const ok1 = await store.replyToPrompt(head, { decision: 'allow_once' })
      assert.equal(ok1, true)
      assert.equal(useAcpModalStore.getState().promptQueue.length, 1)
      assert.equal(useAcpModalStore.getState().promptQueue[0].key, 's-1::req-2')
      assert.equal(rpcCalls[rpcCalls.length - 1].method, 'session.reply')
      assert.equal(rpcCalls[rpcCalls.length - 1].params.decision, 'allow_once')
    } finally {
      globalThis.window = prevWindow
    }
  })
})

describe('isNoiseCopilotSession', () => {
  const baseItem = {
    key: 'native:abc',
    source: 'cli',
    session_id: null,
    native_session_id: 'abc',
    title: null,
    auto_name: null,
    labels: [],
    project_id: null,
    project_name: null,
    worktree_id: null,
    cwd: 'D:\\Workspace\\orca-slim',
    branch: null,
    model: null,
    permission_mode: 'auto',
    status: 'cli',
    last_client_name: 'github/cli',
    events_size_bytes: 12000,
    created_at: 1,
    updated_at: 1,
  }

  it('hides empty and temp/harness CLI clutter while keeping Orca-linked, labeled, and workspace sessions', () => {
    assert.equal(isNoiseCopilotSession(baseItem), false)
    assert.equal(isNoiseCopilotSession({ ...baseItem, events_size_bytes: 1024 }), true)
    assert.equal(
      isNoiseCopilotSession({
        ...baseItem,
        cwd: 'C:\\Users\\ajpla\\AppData\\Local\\Temp\\claude\\fusion-runtime-123',
      }),
      true,
    )
    assert.equal(
      isNoiseCopilotSession({ ...baseItem, cwd: 'D:\\Workspace\\TestOrca' }),
      true,
    )
    // Never hide Orca-linked sessions even if small
    assert.equal(
      isNoiseCopilotSession({
        ...baseItem,
        source: 'orca',
        session_id: 's-1',
        events_size_bytes: 0,
      }),
      false,
    )
    // Never hide user-labeled CLI sessions even if small
    assert.equal(
      isNoiseCopilotSession({
        ...baseItem,
        events_size_bytes: 512,
        labels: ['important'],
      }),
      false,
    )
  })
})
