import {
  House,
  Monitor,
  Download,
  FileText,
  Image,
  Clapperboard,
  Music2,
  HardDrive,
  Folder,
} from 'lucide-react'
import type { Item } from './core'

export const panelTones: Record<string, string> = {
  large: 'blue',
  folders: 'amber',
  dups: 'rose',
  similar: 'emerald',
  old: 'slate',
  empty: 'slate',
  projects: 'cyan',
  temporary: 'amber',
  copies: 'violet',
  image: 'emerald',
  video: 'violet',
  doc: 'blue',
  archive: 'amber',
  app: 'slate',
  audio: 'rose',
  code: 'cyan',
}

export function FileTypeIcon({ file, size = 40 }: { file: Pick<Item, 'kind' | 'ext'>; size?: number }) {
  const compact = size <= 24
  const ext = (file.ext || '').toLowerCase()

  if (file.kind === 'folder') {
    return (
      <svg
        className="ft-icon folder-icon"
        width={Math.round(size * 1.1)}
        height={size}
        viewBox="0 0 48 44"
        fill="none"
        aria-hidden
      >
        {/* Back tab */}
        <path
          d="M4 9.5C4 6.46 6.46 4 9.5 4H18.4C19.8 4 21.14 4.58 22.1 5.6L24.8 8.5H39.5C42.54 8.5 45 10.96 45 14V34.5C45 37.54 42.54 40 39.5 40H9.5C6.46 40 4 37.54 4 34.5V9.5Z"
          fill="#C97A14"
          stroke="#9E5B08"
          strokeWidth={compact ? 2.2 : 1.7}
        />
        {/* Peeking paper sheet */}
        {!compact && <rect x="8.5" y="11" width="31" height="16" rx="2.5" fill="#FFF8E6" stroke="#E5C88B" strokeWidth="1.2" />}
        {/* Front flap */}
        <path
          d="M3 16.5C3 14.01 5.01 12 7.5 12H40.5C42.99 12 45 14.01 45 16.5L43.6 35.2C43.42 37.9 41.18 40 38.47 40H9.53C6.82 40 4.58 37.9 4.4 35.2L3 16.5Z"
          fill="#F0B038"
          stroke="#A8620B"
          strokeWidth={compact ? 2.2 : 1.7}
        />
        {/* Top bevel highlight */}
        <path d="M5.5 14.2H42.5" stroke="#FCD276" strokeWidth={compact ? 2 : 1.6} strokeLinecap="round" />
      </svg>
    )
  }

  if (file.kind === 'image') {
    const isSvg = ext === 'svg'
    return (
      <svg className="ft-icon" width={size} height={size} viewBox="0 0 48 48" fill="none" aria-hidden>
        <rect
          x="3.5"
          y="7.5"
          width="41"
          height="33"
          rx="6"
          fill="#DDF5EE"
          stroke="#0E7D63"
          strokeWidth={compact ? 2.6 : 2.1}
        />
        <circle cx="15.5" cy="17.5" r={compact ? 3.5 : 3.2} fill="#F4B233" />
        <path d="M7 36.5L18.5 22.5L27.5 32.5L33 26L41 36.5H7Z" fill="#0D6E57" />
        <path d="M23 36.5L32.5 25L41 36.5H23Z" fill="#1E9B7D" />
        {isSvg && !compact && (
          <>
            <path d="M12 14C19 9 29 9 36 14" stroke="#0E7D63" strokeWidth="1.6" strokeDasharray="2.5 2" />
            <circle cx="12" cy="14" r="2.1" fill="#FFFFFF" stroke="#0E7D63" strokeWidth="1.6" />
            <circle cx="36" cy="14" r="2.1" fill="#FFFFFF" stroke="#0E7D63" strokeWidth="1.6" />
          </>
        )}
      </svg>
    )
  }

  if (file.kind === 'video') {
    return (
      <svg className="ft-icon" width={size} height={size} viewBox="0 0 48 48" fill="none" aria-hidden>
        <rect
          x="3.5"
          y="8.5"
          width="41"
          height="31"
          rx="6"
          fill="#EAE6FF"
          stroke="#5540C4"
          strokeWidth={compact ? 2.6 : 2.1}
        />
        {/* Top cinema strip */}
        <path d="M3.5 14.5C3.5 11.19 6.19 8.5 9.5 8.5H38.5C41.81 8.5 44.5 11.19 44.5 14.5V16H3.5V14.5Z" fill="#5540C4" />
        {!compact && (
          <>
            <rect x="9" y="10.8" width="4.5" height="3" rx="0.8" fill="#EAE6FF" />
            <rect x="17.5" y="10.8" width="4.5" height="3" rx="0.8" fill="#EAE6FF" />
            <rect x="26" y="10.8" width="4.5" height="3" rx="0.8" fill="#EAE6FF" />
            <rect x="34.5" y="10.8" width="4.5" height="3" rx="0.8" fill="#EAE6FF" />
          </>
        )}
        {/* Centered play badge */}
        <circle cx="24" cy="27.5" r={compact ? 8.5 : 8} fill="#5540C4" />
        <path d="M21.5 23.3L29.5 27.5L21.5 31.7V23.3Z" fill="#FFFFFF" />
      </svg>
    )
  }

  if (file.kind === 'audio') {
    return (
      <svg className="ft-icon" width={size} height={size} viewBox="0 0 48 48" fill="none" aria-hidden>
        <rect
          x="5"
          y="5"
          width="38"
          height="38"
          rx="10"
          fill="#FCE6EE"
          stroke="#C23462"
          strokeWidth={compact ? 2.6 : 2.1}
        />
        {/* Soundwave bars */}
        <rect x="10.5" y="21" width="3" height="10" rx="1.5" fill="#E0527D" />
        <rect x="34.5" y="19" width="3" height="13" rx="1.5" fill="#E0527D" />
        {!compact && (
          <>
            <rect x="10.5" y="15" width="3" height="4" rx="1.5" fill="#E0527D" />
            <rect x="34.5" y="13" width="3" height="4" rx="1.5" fill="#E0527D" />
          </>
        )}
        {/* Double-beamed musical note */}
        <path
          d="M21 31.5V16.2L31 14V28.5"
          stroke="#B82B59"
          strokeWidth={compact ? 3 : 2.6}
          strokeLinecap="round"
          strokeLinejoin="round"
        />
        <path d="M21 20L31 17.8" stroke="#B82B59" strokeWidth={compact ? 2.6 : 2.2} strokeLinecap="round" />
        <circle cx="18.5" cy="32" r="3.6" fill="#B82B59" />
        <circle cx="28.5" cy="29.5" r="3.6" fill="#B82B59" />
      </svg>
    )
  }

  if (file.kind === 'code') {
    const isDataConfig = ['json', 'yaml', 'yml', 'toml', 'ini', 'lock'].includes(ext)
    return (
      <svg className="ft-icon" width={size} height={size} viewBox="0 0 48 48" fill="none" aria-hidden>
        <rect
          x="4"
          y="6.5"
          width="40"
          height="35"
          rx="6"
          fill="#E0F4F8"
          stroke="#0C758C"
          strokeWidth={compact ? 2.6 : 2.1}
        />
        <path d="M4 12.5C4 9.19 6.69 6.5 10 6.5H38C41.31 6.5 44 9.19 44 12.5V14.5H4V12.5Z" fill="#0E7C94" />
        {!compact && (
          <>
            <circle cx="10" cy="10.5" r="1.4" fill="#A5E5F0" />
            <circle cx="15" cy="10.5" r="1.4" fill="#A5E5F0" />
            <circle cx="20" cy="10.5" r="1.4" fill="#A5E5F0" />
          </>
        )}
        {isDataConfig ? (
          <path
            d="M19 20.5C16.8 20.5 16 21.6 16 23.5V25.5C16 26.8 15 27.5 13.8 27.5C15 27.5 16 28.2 16 29.5V31.5C16 33.4 16.8 34.5 19 34.5M29 20.5C31.2 20.5 32 21.6 32 23.5V25.5C32 26.8 33 27.5 34.2 27.5C33 27.5 32 28.2 32 29.5V31.5C32 33.4 31.2 34.5 29 34.5"
            stroke="#0A5E71"
            strokeWidth={compact ? 2.8 : 2.5}
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        ) : (
          <path
            d="M17.5 22.5L12 28L17.5 33.5M30.5 22.5L36 28L30.5 33.5M26 20.5L22 35.5"
            stroke="#0A5E71"
            strokeWidth={compact ? 2.8 : 2.4}
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        )}
      </svg>
    )
  }

  if (file.kind === 'archive') {
    if (ext === 'iso') {
      return (
        <svg className="ft-icon" width={size} height={size} viewBox="0 0 48 48" fill="none" aria-hidden>
          <circle cx="24" cy="24" r="19" fill="#FBF0DA" stroke="#8C5914" strokeWidth={compact ? 2.6 : 2.1} />
          <path d="M12.5 11.5L21 20M27 28L35.5 36.5" stroke="#D9A045" strokeWidth="2.4" strokeLinecap="round" />
          <circle cx="24" cy="24" r="6.5" fill="#FFFFFF" stroke="#8C5914" strokeWidth="2" />
          <circle cx="24" cy="24" r="2.2" fill="#8C5914" />
        </svg>
      )
    }
    return (
      <svg className="ft-icon" width={size} height={size} viewBox="0 0 48 48" fill="none" aria-hidden>
        <rect
          x="7.5"
          y="4.5"
          width="33"
          height="39"
          rx="6"
          fill="#FBF0DA"
          stroke="#9A6316"
          strokeWidth={compact ? 2.6 : 2.1}
        />
        {/* Vertical zipper band */}
        <rect x="21" y="5.5" width="6" height="37" fill="#E6C384" />
        <path
          d="M21 10H24M24 14H27M21 18H24M24 22H27M21 34H24M24 38H27"
          stroke="#8C560D"
          strokeWidth="2"
          strokeLinecap="round"
        />
        {/* Solid zipper puller */}
        <rect x="19.5" y="24.5" width="9" height="8" rx="2" fill="#8C560D" />
        <circle cx="24" cy="29" r="1.4" fill="#FBF0DA" />
      </svg>
    )
  }

  if (file.kind === 'app') {
    return (
      <svg className="ft-icon" width={size} height={size} viewBox="0 0 48 48" fill="none" aria-hidden>
        {/* Top face */}
        <path d="M24 5.5L41 14.5L24 23.5L7 14.5L24 5.5Z" fill="#DCE5F2" stroke="#334361" strokeWidth="2" strokeLinejoin="round" />
        {/* Left face */}
        <path d="M7 14.5L24 23.5V42.5L7 33.5V14.5Z" fill="#6B80A6" stroke="#334361" strokeWidth="2" strokeLinejoin="round" />
        {/* Right face */}
        <path d="M41 14.5L24 23.5V42.5L41 33.5V14.5Z" fill="#425578" stroke="#334361" strokeWidth="2" strokeLinejoin="round" />
        {/* Tape seam */}
        {!compact && <path d="M15.5 10L32.5 19" stroke="#425578" strokeWidth="2.2" strokeLinecap="round" />}
      </svg>
    )
  }

  if (file.kind === 'doc') {
    if (ext === 'pdf') {
      return (
        <svg className="ft-icon" width={size} height={size} viewBox="0 0 48 48" fill="none" aria-hidden>
          <path
            d="M9 5.5C9 4.4 9.9 3.5 11 3.5H30L39 12.5V42.5C39 43.6 38.1 44.5 37 44.5H11C9.9 44.5 9 43.6 9 42.5V5.5Z"
            fill="var(--ft-paper)"
            stroke="#C4322B"
            strokeWidth={compact ? 2.6 : 2}
            strokeLinejoin="round"
          />
          <path d="M30 3.5V12.5H39L30 3.5Z" fill="#F6D2CF" stroke="#C4322B" strokeWidth="1.6" strokeLinejoin="round" />
          {/* Crimson PDF ribbon */}
          <rect x="6" y="16" width="32" height={compact ? 12 : 13} rx="3" fill="#C9332B" />
          {compact ? (
            <path d="M12.5 22H31.5" stroke="#FFFFFF" strokeWidth="2.8" strokeLinecap="round" />
          ) : (
            <text
              x="22"
              y="26"
              textAnchor="middle"
              fill="#FFFFFF"
              fontSize="10.2"
              fontWeight="800"
              fontFamily="Segoe UI, sans-serif"
              letterSpacing="0.5"
            >
              PDF
            </text>
          )}
          <path d="M14 34H34M14 39H27" stroke="#C4322B" strokeWidth="2.2" strokeLinecap="round" opacity="0.72" />
        </svg>
      )
    }

    if (['xlsx', 'xls', 'csv', 'tsv'].includes(ext)) {
      return (
        <svg className="ft-icon" width={size} height={size} viewBox="0 0 48 48" fill="none" aria-hidden>
          <path
            d="M9 5.5C9 4.4 9.9 3.5 11 3.5H30L39 12.5V42.5C39 43.6 38.1 44.5 37 44.5H11C9.9 44.5 9 43.6 9 42.5V5.5Z"
            fill="var(--ft-paper)"
            stroke="#187A48"
            strokeWidth={compact ? 2.6 : 2}
            strokeLinejoin="round"
          />
          <path d="M30 3.5V12.5H39L30 3.5Z" fill="#C9EBD8" stroke="#187A48" strokeWidth="1.6" strokeLinejoin="round" />
          {/* Table grid */}
          <rect x="13.5" y="18" width="21" height="19.5" rx="2" fill="#D8F3E5" stroke="#187A48" strokeWidth="1.8" />
          <rect x="13.5" y="18" width="21" height="6" rx="1.5" fill="#1C854F" />
          <path d="M21 24V37.5M13.5 30.5H34.5" stroke="#187A48" strokeWidth="1.7" />
        </svg>
      )
    }

    if (['ppt', 'pptx'].includes(ext)) {
      return (
        <svg className="ft-icon" width={size} height={size} viewBox="0 0 48 48" fill="none" aria-hidden>
          {/* Stand */}
          <path d="M24 37V43M17 43H31" stroke="#C24E19" strokeWidth="2.4" strokeLinecap="round" />
          {/* Slide frame */}
          <rect
            x="4"
            y="8"
            width="40"
            height="29"
            rx="5"
            fill="#FCECE4"
            stroke="#C24E19"
            strokeWidth={compact ? 2.6 : 2.1}
          />
          {/* Pie chart wedge */}
          <circle cx="17" cy="22.5" r="6.5" fill="#F4BFA6" stroke="#C24E19" strokeWidth="1.8" />
          <path d="M17 22.5V16A6.5 6.5 0 0 1 23.5 22.5H17Z" fill="#D45B22" />
          {/* Slide bullets */}
          <path d="M27.5 19H38M27.5 24.5H36M27.5 30H33.5" stroke="#C24E19" strokeWidth="2.4" strokeLinecap="round" />
        </svg>
      )
    }

    if (['md', 'markdown'].includes(ext)) {
      return (
        <svg className="ft-icon" width={size} height={size} viewBox="0 0 48 48" fill="none" aria-hidden>
          <path
            d="M9 5.5C9 4.4 9.9 3.5 11 3.5H30L39 12.5V42.5C39 43.6 38.1 44.5 37 44.5H11C9.9 44.5 9 43.6 9 42.5V5.5Z"
            fill="var(--ft-paper)"
            stroke="#3850A8"
            strokeWidth={compact ? 2.6 : 2}
            strokeLinejoin="round"
          />
          <path d="M30 3.5V12.5H39L30 3.5Z" fill="#D8E0FA" stroke="#3850A8" strokeWidth="1.6" strokeLinejoin="round" />
          <rect x="13" y="18.5" width="22" height="17" rx="3" fill="#E6ECFD" stroke="#3850A8" strokeWidth="1.8" />
          <path
            d="M16.5 31V23L20.5 27.5L24.5 23V31M30 23V30.5M27.5 28L30 30.8L32.5 28"
            stroke="#293E8E"
            strokeWidth="2.1"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        </svg>
      )
    }

    // Default document (docx, doc, txt, rtf, epub, odt, log)
    const isPlainText = ['txt', 'log'].includes(ext)
    const strokeHex = isPlainText ? '#3B6E8C' : '#235EB5'
    const fillHex = isPlainText ? '#D4E9F5' : '#D5E4FA'
    const barHex = isPlainText ? '#3B6E8C' : '#2B6CCB'
    return (
      <svg className="ft-icon" width={size} height={size} viewBox="0 0 48 48" fill="none" aria-hidden>
        <path
          d="M9 5.5C9 4.4 9.9 3.5 11 3.5H30L39 12.5V42.5C39 43.6 38.1 44.5 37 44.5H11C9.9 44.5 9 43.6 9 42.5V5.5Z"
          fill="var(--ft-paper)"
          stroke={strokeHex}
          strokeWidth={compact ? 2.6 : 2}
          strokeLinejoin="round"
        />
        <path d="M30 3.5V12.5H39L30 3.5Z" fill={fillHex} stroke={strokeHex} strokeWidth="1.6" strokeLinejoin="round" />
        {/* Solid header accent */}
        <rect x="14" y="17" width="16" height="4.5" rx="2" fill={barHex} />
        <path
          d="M14 27H34M14 33H34M14 39H26"
          stroke={barHex}
          strokeWidth={compact ? 2.6 : 2.3}
          strokeLinecap="round"
          opacity="0.88"
        />
      </svg>
    )
  }

  // Other / unknown file
  return (
    <svg className="ft-icon" width={size} height={size} viewBox="0 0 48 48" fill="none" aria-hidden>
      <path
        d="M9 5.5C9 4.4 9.9 3.5 11 3.5H30L39 12.5V42.5C39 43.6 38.1 44.5 37 44.5H11C9.9 44.5 9 43.6 9 42.5V5.5Z"
        fill="var(--ft-paper)"
        stroke="#5B6B6E"
        strokeWidth={compact ? 2.6 : 2}
        strokeLinejoin="round"
      />
      <path
        d="M30 3.5V12.5H39L30 3.5Z"
        fill="var(--ft-paper-fold)"
        stroke="#5B6B6E"
        strokeWidth="1.6"
        strokeLinejoin="round"
      />
      <path d="M15 24H33M15 31H27" stroke="var(--ft-paper-line)" strokeWidth="2.4" strokeLinecap="round" />
    </svg>
  )
}

export function StatusIcon({
  kind,
  size = 17,
}: {
  kind: 'success' | 'warning' | 'error' | 'loading' | 'info'
  size?: number
}) {
  if (kind === 'loading') {
    return (
      <svg className="status-icon spin" width={size} height={size} viewBox="0 0 24 24" fill="none" aria-hidden>
        <circle cx="12" cy="12" r="9" stroke="currentColor" strokeWidth="2.6" opacity="0.24" />
        <path d="M12 3A9 9 0 0 1 21 12" stroke="currentColor" strokeWidth="2.6" strokeLinecap="round" />
      </svg>
    )
  }
  if (kind === 'success') {
    return (
      <svg className="status-icon" width={size} height={size} viewBox="0 0 24 24" fill="none" aria-hidden>
        <circle cx="12" cy="12" r="10" fill="var(--ok)" />
        <path d="M7.5 12.3L10.6 15.3L16.8 9" stroke="#FFFFFF" strokeWidth="2.4" strokeLinecap="round" strokeLinejoin="round" />
      </svg>
    )
  }
  if (kind === 'warning') {
    return (
      <svg className="status-icon" width={size} height={size} viewBox="0 0 24 24" fill="none" aria-hidden>
        <path
          d="M10.4 4.2C11.1 2.95 12.9 2.95 13.6 4.2L21.3 17.9C22 19.15 21.1 20.7 19.7 20.7H4.3C2.9 20.7 2 19.15 2.7 17.9L10.4 4.2Z"
          fill="var(--warn)"
        />
        <path d="M12 9V14" stroke="#FFFFFF" strokeWidth="2.3" strokeLinecap="round" />
        <circle cx="12" cy="17.2" r="1.25" fill="#FFFFFF" />
      </svg>
    )
  }
  if (kind === 'error') {
    return (
      <svg className="status-icon" width={size} height={size} viewBox="0 0 24 24" fill="none" aria-hidden>
        <circle cx="12" cy="12" r="10" fill="var(--err)" />
        <path d="M9 9L15 15M15 9L9 15" stroke="#FFFFFF" strokeWidth="2.3" strokeLinecap="round" />
      </svg>
    )
  }
  return (
    <svg className="status-icon" width={size} height={size} viewBox="0 0 24 24" fill="none" aria-hidden>
      <circle cx="12" cy="12" r="10" fill="var(--info)" />
      <path d="M12 11V16.5" stroke="#FFFFFF" strokeWidth="2.3" strokeLinecap="round" />
      <circle cx="12" cy="7.8" r="1.25" fill="#FFFFFF" />
    </svg>
  )
}

const quickAccessMap: Record<string, [typeof Folder, string]> = {
  主目录: [House, 'qa-home'],
  桌面: [Monitor, 'qa-desktop'],
  下载: [Download, 'qa-download'],
  文档: [FileText, 'qa-doc'],
  图片: [Image, 'qa-image'],
  视频: [Clapperboard, 'qa-video'],
  音乐: [Music2, 'qa-audio'],
  磁盘: [HardDrive, 'qa-drive'],
}

export function QuickAccessIcon({ name }: { name: string }) {
  const [Glyph, cls] = quickAccessMap[name] || [Folder, 'qa-folder']
  return <Glyph className={'qa-icon ' + cls} />
}

export function EmptyPreviewIcon() {
  return (
    <svg className="empty-graphic" width="52" height="52" viewBox="0 0 52 52" fill="none" aria-hidden>
      <rect x="8" y="10" width="28" height="34" rx="5" fill="var(--well)" stroke="var(--edge)" strokeWidth="2" />
      <rect x="16" y="6" width="28" height="34" rx="5" fill="var(--bg)" stroke="var(--edge)" strokeWidth="2" />
      <path d="M22 16H38M22 22H33" stroke="var(--quiet)" strokeWidth="2.2" strokeLinecap="round" />
      <circle cx="33" cy="31" r="7.5" fill="var(--faint)" stroke="var(--mark)" strokeWidth="2.2" />
      <path d="M38.5 36.5L43.5 41.5" stroke="var(--mark)" strokeWidth="2.5" strokeLinecap="round" />
    </svg>
  )
}
