// Unified Nano Banana 3 Sanguo War Room asset paths (served from desktop/public/themes/sanguo/).
export const SANGUO_ASSETS = {
  appIcon: './icon.png',
  warMap: './themes/sanguo/war-map.jpg',
  build: './themes/sanguo/build.png',
  triage: './themes/sanguo/triage.png',
  fleet: './themes/sanguo/fleet.png',
  memory: './themes/sanguo/memory.png',
  botLead: './themes/sanguo/bot-lead.png',
  botWorker: './themes/sanguo/bot-worker.png',
  botEa: './themes/sanguo/bot-ea.png',
  sendArrow: './themes/sanguo/send-arrow.png',
  sealApprove: './themes/sanguo/seal-approve.png',
} as const

export function sanguoBotEmblem(botId: string): string {
  const id = botId.trim().toLowerCase()
  if (id === 'lead' || id === 'cos') return SANGUO_ASSETS.botLead
  if (id === 'ea') return SANGUO_ASSETS.botEa
  return SANGUO_ASSETS.botWorker
}
