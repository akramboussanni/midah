export interface Modifiers {
  ctrl: boolean;
  alt: boolean;
  shift: boolean;
  meta: boolean;
}

export interface Hotkey {
  key: string;
  modifiers: Modifiers;
  /** The desktop owns this hotkey; `key` is its own name for the whole combination. */
  system?: boolean;
  /** Midah can't change the key itself, only open the desktop's settings. */
  locked?: boolean;
  /** Why the last key picked wasn't taken. */
  problem?: string;
}

export interface Sound {
  id: string;
  name: string;
  display_name?: string;
  file_path: string;
  category?: string;
  categories?: string[];
  hotkey?: Hotkey;
  volume: number;
  startPosition?: number;
  duration?: number;
  created_at: string;
  updated_at: string;
}

export interface AudioDevice {
  name: string;
  label: string;
  is_default: boolean;
  device_type: string;
}

export type TabType = 'sounds' | 'youtube' | 'settings';
export type ViewType = 'grid' | 'list';

export interface VideoInfo {
  id: string;
  title: string;
  description: string;
  duration?: string;
  thumbnail: string;
  channel_title: string;
  published_at: string;
  view_count?: number;
}

export interface SearchResult {
  videos: VideoInfo[];
  next_page_token?: string;
}

export interface DownloadProgress {
  video_id: string;
  status: string;
  progress: number;
  downloaded_bytes?: number;
  total_bytes?: number;
}

export interface HotkeyBinding {
  id: string;
  hotkey: string;
  action: 'PlaySound' | 'StopAllSounds' | 'PauseLast' | 'ResumeLast' | 'StopLast';
  soundId?: string;
  createdAt: string;
}

export interface GlobalHotkey {
  key: string;
  value: string;
  updatedAt: string;
}

export type FrontendHotkeyBinding = HotkeyBinding; 
export interface MicDevice {
  id: string;
  label: string;
  is_default: boolean;
  enabled: boolean;
}

export interface MicStatus {
  platform: string;
  supported: boolean;
  active: boolean;
  devices: MicDevice[];
  message?: string | null;
  mode?: 'filter' | 'virtual' | null;
}

export interface VoiceStatus {
  strength: 'Light' | 'Balanced' | 'Strong';
  noiseSupported: boolean;
  noiseModel: 'dpdfnet2' | 'dpdfnet8' | 'deepfilter' | 'voxlock';
  filterReady: boolean;
  enabled: boolean;
  folder: string;
  installed: boolean;
  learned: boolean;
  file?: string | null;
  size?: number | null;
  received: number;
  state: 'off' | 'connecting' | 'verifying' | 'downloading' | 'loading' | 'learning' | 'on' | 'waiting' | 'unsupported' | 'error';
  progress?: number | null;
  message?: string | null;
}

export interface HotkeyStatus {
  /** "portal": Wayland, through the desktop. "x11": Wayland without that, so only some windows. */
  backend: 'native' | 'portal' | 'x11';
  error?: string | null;
  waiting: boolean;
  /** Key in use per binding id, as the desktop names it; empty when the hotkey isn't active. */
  triggers: Record<string, string>;
  canConfigure: boolean;
  /** Midah can change keys itself. */
  canSet: boolean;
  rejected: Record<string, string>;
}
