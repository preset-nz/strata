import { invoke } from "@tauri-apps/api/core"

export type Channel = {
  name: string
  /** How the file stores it, in words. */
  stored: string
}

export type Channels = {
  /** The file has a colour picture. */
  picture: boolean
  channels: Channel[]
}

/** Empty for anything but an EXR. */
export function exrChannels(id: string): Promise<Channels> {
  return invoke<Channels>("exr_channels", { id })
}

/** One channel drawn as a PNG. */
export function exrChannel(id: string, name: string): Promise<ArrayBuffer> {
  return invoke<ArrayBuffer>("exr_channel", { id, name })
}
