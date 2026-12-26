import type { SVGProps } from 'react'

type IconProps = SVGProps<SVGSVGElement> & { size?: number }

const baseSvg = (size: number): SVGProps<SVGSVGElement> => ({
  width: size,
  height: size,
  viewBox: '0 0 24 24',
  fill: 'none',
  stroke: 'currentColor',
  strokeWidth: 1.65,
  strokeLinecap: 'round',
  strokeLinejoin: 'round',
  'aria-hidden': true,
})

/** 营盘 · Build: Crossed halberd & feathered war arrow (crisp X silhouette) */
export function SanguoBuildIcon({ size = 18, ...props }: IconProps) {
  return (
    <svg {...baseSvg(size)} {...props}>
      {/* Halberd shaft + crescent side-blade */}
      <path d="M5 19L18.5 5.5" />
      <path d="M15.5 4.5L19.5 4.5L19.5 8.5" />
      <path d="M14 7.5C15.5 9 18 9 19.5 7.5" />
      {/* Crossed feathered war arrow */}
      <path d="M19 19L5.5 5.5" />
      <path d="M4.5 9V4.5H9" />
      <path d="M17.5 19.5L20 17" />
      <path d="M16 18L18.5 15.5" />
    </svg>
  )
}

/** 虎符 · Triage: Imperial notched Tiger Tally seal with flame core */
export function SanguoTriageIcon({ size = 18, ...props }: IconProps) {
  return (
    <svg {...baseSvg(size)} {...props}>
      <path d="M7 3.5H17L20 7.5V16.5L17 20.5H7L4 16.5V7.5L7 3.5Z" />
      <path d="M12 3.5V7.5" />
      <path d="M12 16.5V20.5" />
      <path d="M12 8.5C13.8 10 14.5 11.4 14.5 12.8C14.5 14.3 13.4 15.5 12 15.5C10.6 15.5 9.5 14.3 9.5 12.8C9.5 11.4 10.2 10 12 8.5Z" />
    </svg>
  )
}

/** 将台 · Fleet: Armored Three Kingdoms warhorse silhouette */
export function SanguoFleetIcon({ size = 18, ...props }: IconProps) {
  return (
    <svg {...baseSvg(size)} {...props}>
      <path d="M6 20H18" />
      <path d="M8 20V16.5C8 14.5 9.5 13 11 12L9.5 10.5L7 11.5L5.5 10L8 6.5L9.5 4L12 5.5C14.8 5.5 17 7.8 17 11.2V14.5C17 16.8 16 18.5 15.5 20" />
      <path d="M12.5 8.5H12.51" strokeWidth={2.2} />
      <path d="M14.5 10.5C15.5 11.5 15.5 13.5 14.5 15" />
    </svg>
  )
}

/** 兵书 · Memory: Tied bamboo war scroll */
export function SanguoMemoryIcon({ size = 18, ...props }: IconProps) {
  return (
    <svg {...baseSvg(size)} {...props}>
      <rect x="4" y="5" width="16" height="14" rx="2" />
      <path d="M8 5V19" />
      <path d="M12 5V19" />
      <path d="M16 5V19" />
      <path d="M3 10.5H21" />
      <path d="M3 13.5H21" />
    </svg>
  )
}

/** @lead: Zhuge Liang feather fan */
export function SanguoLeadIcon({ size = 15, ...props }: IconProps) {
  return (
    <svg {...baseSvg(size)} {...props}>
      <path d="M5 19L10.5 13.5" />
      <path d="M10.5 13.5C8.5 10.5 9.5 6 13.5 4.5C17 3.2 20 5.5 19.5 9.5C19 13 14.5 15.5 10.5 13.5Z" />
      <path d="M10.5 13.5L17 7" />
      <path d="M13 11L13.5 6.5" />
      <path d="M13 11L17.5 10.5" />
    </svg>
  )
}

/** @worker: Winged vanguard spear */
export function SanguoWorkerIcon({ size = 15, ...props }: IconProps) {
  return (
    <svg {...baseSvg(size)} {...props}>
      <path d="M12 3V21" />
      <path d="M12 3L15.5 8.5L12 11L8.5 8.5L12 3Z" />
      <path d="M8 12.5C9.5 13.5 14.5 13.5 16 12.5" />
    </svg>
  )
}

/** @ea: Imperial bronze seal stamp */
export function SanguoEaIcon({ size = 15, ...props }: IconProps) {
  return (
    <svg {...baseSvg(size)} {...props}>
      <rect x="5" y="13" width="14" height="6.5" rx="1.2" />
      <path d="M9 13V9.5C9 7.8 10.3 6.5 12 6.5C13.7 6.5 15 7.8 15 9.5V13" />
      <path d="M8 16.25H16" />
    </svg>
  )
}

/** 鸣箭出兵 · Send signal arrow */
export function SanguoSendArrowIcon({ size = 16, ...props }: IconProps) {
  return (
    <svg {...baseSvg(size)} {...props}>
      <path d="M4.5 19.5L19.5 4.5" />
      <path d="M13 4.5H19.5V11" />
      <path d="M4 15.5L7.5 16.5L8.5 20" />
      <path d="M7.5 12L10.5 13L11.5 16" />
    </svg>
  )
}

/** 准奏 · Carved cinnabar chop seal */
export function SanguoSealApproveIcon({ size = 14, ...props }: IconProps) {
  return (
    <svg {...baseSvg(size)} {...props}>
      <rect x="3.5" y="3.5" width="17" height="17" rx="2" />
      <rect x="6.5" y="6.5" width="11" height="11" rx="0.8" />
      <path d="M9.5 12L11.3 13.8L14.8 10.2" />
    </svg>
  )
}

export function SanguoBotIcon({ botId, size = 14 }: { botId: string; size?: number }) {
  if (botId === 'lead') return <SanguoLeadIcon size={size} className="sanguo-vec-icon" />
  if (botId === 'ea') return <SanguoEaIcon size={size} className="sanguo-vec-icon" />
  return <SanguoWorkerIcon size={size} className="sanguo-vec-icon" />
}

/**
 * Subtle antique-gold ink line art resting at the bottom of the left Worktree sidebar.
 * Automatically dims when the worktree list grows long, and never takes layout space.
 */
export function SanguoSidebarOrnament({ dense = false }: { dense?: boolean }) {
  return (
    <div
      className={`sanguo-sidebar-ornament ${dense ? 'dense' : ''}`}
      aria-hidden="true"
    >
      <svg
        viewBox="0 0 240 210"
        fill="none"
        xmlns="http://www.w3.org/2000/svg"
        className="sanguo-sidebar-ornament-svg"
        preserveAspectRatio="xMidYMax meet"
      >
        {/* Distant mountain peaks & tactical contour ridges */}
        <path
          d="M0 165 L34 128 L62 146 L108 98 L148 134 L184 106 L222 142 L240 130"
          stroke="currentColor"
          strokeWidth="1.1"
          opacity="0.55"
        />
        <path
          d="M0 182 L48 148 L88 164 L132 126 L176 156 L216 138 L240 152"
          stroke="currentColor"
          strokeWidth="0.85"
          opacity="0.38"
        />
        {/* Auspicious drifting cloud scroll (祥云) */}
        <path
          d="M22 86 C36 86 40 76 52 76 C64 76 66 84 78 84 C90 84 96 78 106 82"
          stroke="currentColor"
          strokeWidth="1"
          strokeLinecap="round"
          opacity="0.45"
        />
        <path
          d="M148 72 C158 68 168 74 180 74 C192 74 198 66 212 68 C220 69 224 74 230 74"
          stroke="currentColor"
          strokeWidth="0.95"
          strokeLinecap="round"
          opacity="0.4"
        />
        {/* Crossed war banners & lance tips on mountain crest */}
        <path d="M108 98 V46" stroke="currentColor" strokeWidth="1.15" opacity="0.6" />
        <path
          d="M108 50 L132 57 L125 65 L133 72 L108 74"
          stroke="currentColor"
          strokeWidth="1"
          opacity="0.52"
        />
        <path d="M96 108 L82 64" stroke="currentColor" strokeWidth="0.95" opacity="0.4" />
        <path d="M122 110 L138 68" stroke="currentColor" strokeWidth="0.95" opacity="0.4" />
        {/* Stylized Orca crest surging along lower waves (沧海鲸波) */}
        <path
          d="M18 194 C48 176 86 178 118 190 C148 201 188 196 226 180"
          stroke="currentColor"
          strokeWidth="1.15"
          strokeLinecap="round"
          opacity="0.52"
        />
        <path
          d="M78 182 C96 164 128 162 150 176 C138 174 124 176 112 184"
          stroke="currentColor"
          strokeWidth="1.2"
          strokeLinecap="round"
          opacity="0.65"
        />
        <path
          d="M114 166 L120 153 L128 166"
          stroke="currentColor"
          strokeWidth="1.15"
          strokeLinejoin="round"
          opacity="0.65"
        />
        {/* Corner Huiwen frame accent (回纹角饰) */}
        <path
          d="M10 202 H28 V196 H16 V186 H10 V202 Z"
          stroke="currentColor"
          strokeWidth="0.9"
          opacity="0.35"
        />
        <path
          d="M230 202 H212 V196 H224 V186 H230 V202 Z"
          stroke="currentColor"
          strokeWidth="0.9"
          opacity="0.35"
        />
      </svg>
    </div>
  )
}

/**
 * Dual-flank Sanguo war-campaign line-art panels flanking the centered 46rem chat column.
 * Leaves the central reading channel completely clean while decorating wide left & right margins.
 */
export function SanguoChatFlanks() {
  return (
    <div className="sanguo-chat-flanks" aria-hidden="true">
      {/* Left Flank: War banners, halberd/arrows, river-mountain tactical map & Orca wave */}
      <div className="sanguo-flank sanguo-flank-left">
        <svg
          viewBox="0 0 220 760"
          fill="none"
          xmlns="http://www.w3.org/2000/svg"
          className="sanguo-flank-svg"
          preserveAspectRatio="xMinYMid slice"
        >
          {/* Vertical scroll border + top/bottom Huiwen corner brackets */}
          <path d="M16 24 V736" stroke="currentColor" strokeWidth="1" opacity="0.32" />
          <path d="M22 40 V720" stroke="currentColor" strokeWidth="0.6" strokeDasharray="4 6" opacity="0.22" />
          <path d="M16 24 H44 V32 H24 V48 H16" stroke="currentColor" strokeWidth="1.1" opacity="0.48" />
          <path d="M16 736 H44 V728 H24 V712 H16" stroke="currentColor" strokeWidth="1.1" opacity="0.48" />

          {/* Upper tactical star constellation (北斗七星) */}
          <path
            d="M48 92 L76 106 L96 124 L118 148 L142 142 L134 172 L106 174 Z"
            stroke="currentColor"
            strokeWidth="0.85"
            strokeDasharray="3 4"
            opacity="0.42"
          />
          {[
            [48, 92],
            [76, 106],
            [96, 124],
            [118, 148],
            [142, 142],
            [134, 172],
            [106, 174],
          ].map(([cx, cy], idx) => (
            <circle key={idx} cx={cx} cy={cy} r="2.2" fill="currentColor" opacity="0.58" />
          ))}

          {/* Mid-height crossed halberd & feathered arrows crest */}
          <g opacity="0.55" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round">
            <path d="M46 392 L148 274" strokeWidth="1.4" />
            <path d="M132 272 L152 270 L148 290" strokeWidth="1.35" />
            <path d="M126 292 C136 300 150 298 156 286" strokeWidth="1.25" />
            <path d="M144 388 L52 282" strokeWidth="1.3" />
            <path d="M48 296 L50 278 L68 282" strokeWidth="1.3" />
            <path d="M132 374 L148 364" strokeWidth="1.1" />
            <path d="M124 365 L140 355" strokeWidth="1.1" />
            {/* Flowing war banner ribbon */}
            <path d="M62 294 C88 264 114 274 134 252 C122 268 124 282 140 290" strokeWidth="0.95" opacity="0.7" />
          </g>

          {/* Tactical map contour lines & winding river */}
          <path
            d="M28 456 C62 438 92 468 128 450 C154 436 176 452 198 442"
            stroke="currentColor"
            strokeWidth="0.95"
            opacity="0.34"
          />
          <path
            d="M28 480 C70 462 98 492 140 472 C164 460 184 474 202 466"
            stroke="currentColor"
            strokeWidth="0.75"
            strokeDasharray="5 5"
            opacity="0.28"
          />

          {/* Lower mountain ridge + surging Orca crest wave */}
          <path
            d="M20 648 L56 592 L88 618 L128 564 L168 614 L204 590"
            stroke="currentColor"
            strokeWidth="1.2"
            opacity="0.46"
          />
          <path
            d="M24 686 C64 654 116 656 164 680 C180 688 194 688 206 682"
            stroke="currentColor"
            strokeWidth="1.25"
            strokeLinecap="round"
            opacity="0.52"
          />
          <path
            d="M66 664 C92 640 132 638 158 658 C140 656 122 659 104 670"
            stroke="currentColor"
            strokeWidth="1.35"
            strokeLinecap="round"
            opacity="0.62"
          />
          <path d="M112 642 L120 626 L130 644" stroke="currentColor" strokeWidth="1.25" opacity="0.62" />
        </svg>
      </div>

      {/* Right Flank: Armored warhorse, bamboo scroll, cloud swirls & beacon watchtower */}
      <div className="sanguo-flank sanguo-flank-right">
        <svg
          viewBox="0 0 220 760"
          fill="none"
          xmlns="http://www.w3.org/2000/svg"
          className="sanguo-flank-svg"
          preserveAspectRatio="xMaxYMid slice"
        >
          {/* Vertical scroll border + top/bottom Huiwen corner brackets */}
          <path d="M204 24 V736" stroke="currentColor" strokeWidth="1" opacity="0.32" />
          <path d="M198 40 V720" stroke="currentColor" strokeWidth="0.6" strokeDasharray="4 6" opacity="0.22" />
          <path d="M204 24 H176 V32 H196 V48 H204" stroke="currentColor" strokeWidth="1.1" opacity="0.48" />
          <path d="M204 736 H176 V728 H196 V712 H204" stroke="currentColor" strokeWidth="1.1" opacity="0.48" />

          {/* Upper compass rose / military formation ring (八卦阵盘) */}
          <g opacity="0.46" stroke="currentColor">
            <circle cx="122" cy="126" r="42" strokeWidth="1" />
            <circle cx="122" cy="126" r="28" strokeWidth="0.75" strokeDasharray="3 4" />
            <path d="M122 72 V180 M68 126 H176" strokeWidth="0.85" />
            <path d="M122 84 L130 118 L164 126 L130 134 L122 168 L114 134 L80 126 L114 118 Z" strokeWidth="1" />
          </g>

          {/* Mid-height armored warhorse line-art crest (铁骑) */}
          <g opacity="0.56" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round">
            <path
              d="M66 392 C72 362 84 344 102 332 L88 318 L70 324 L60 310 L82 284 L96 264 L118 276 C144 278 164 300 166 332 C168 356 158 378 148 394"
              strokeWidth="1.45"
            />
            <path d="M114 294 C132 298 146 314 148 336" strokeWidth="1.1" opacity="0.75" />
            <path d="M92 346 C114 342 134 348 150 362" strokeWidth="1.05" opacity="0.7" />
            <path d="M52 404 H174" strokeWidth="1" opacity="0.5" />
            {/* Wind/cloud sweep behind steed */}
            <path d="M148 292 C166 286 178 294 190 288" strokeWidth="0.95" opacity="0.6" />
            <path d="M158 316 C172 312 182 320 194 316" strokeWidth="0.9" opacity="0.5" />
          </g>

          {/* Bamboo military scroll & seal motif */}
          <g opacity="0.4" stroke="currentColor">
            <rect x="64" y="454" width="112" height="44" rx="4" strokeWidth="1" />
            <path d="M84 454 V498 M104 454 V498 M124 454 V498 M144 454 V498 M160 454 V498" strokeWidth="0.75" />
            <path d="M58 468 H182 M58 484 H182" strokeWidth="0.85" />
          </g>

          {/* Lower fortress watchtower & mountain ridges (烽火台) */}
          <g opacity="0.48" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round">
            <path d="M24 656 L72 608 L112 630 L150 588 L196 636" strokeWidth="1.2" />
            <path d="M138 588 L142 558 H162 L166 588" strokeWidth="1.15" />
            <path d="M136 558 H168 M142 552 V558 M152 552 V558 M162 552 V558" strokeWidth="1.1" />
            {/* Beacon smoke wisps */}
            <path d="M152 546 C148 534 160 526 154 514" strokeWidth="0.9" strokeDasharray="3 3" opacity="0.7" />
            {/* Lower cloud scroll */}
            <path
              d="M36 688 C58 676 82 686 106 678 C130 670 154 684 184 676"
              strokeWidth="1.1"
              opacity="0.55"
            />
          </g>
        </svg>
      </div>
    </div>
  )
}
