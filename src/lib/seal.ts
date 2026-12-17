import { invoke } from "@tauri-apps/api/core";
import type { SealCheck } from "./types";

export const sealCheck = () => invoke<SealCheck>("seal_check");

function recovery(command: string) {
  return (password: string, expectedDigest: string) =>
    invoke<SealCheck>(command, { password, expectedDigest });
}

export const sealInitialize = recovery("seal_initialize");
export const sealRestore = recovery("seal_restore");
export const sealAccept = recovery("seal_accept");
export const sealReset = recovery("seal_reset");

export const isSealStale = (e: unknown) => String(e).includes("SEAL_STALE");
export const isSealNeedsUnlock = (e: unknown) => String(e).includes("SEAL_NEEDS_UNLOCK");
export const isSealBlocked = (e: unknown) => String(e).includes("SEAL_BLOCKED");
