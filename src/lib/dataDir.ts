// 활성 데이터 폴더 짧은 경로(`~/.kura` 또는 기존 설치 `~/.jigap`) 조회·프리로드 훅.

import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

let cachedLabel: string | null = null;
let inflight: Promise<string> | null = null;

function fetchLabel(): Promise<string> {
  if (cachedLabel) return Promise.resolve(cachedLabel);
  if (!inflight) {
    inflight = invoke<string>("get_data_dir_label")
      .then((value) => {
        if (value) cachedLabel = value;
        return cachedLabel ?? "~/.kura";
      })
      .catch(() => "~/.kura")
      .finally(() => {
        inflight = null;
      });
  }
  return inflight;
}

/** 앱 시작 시 1회 미리 읽어 기존 `~/.jigap` 화면의 초기 깜빡임을 막는다. */
export function initDataDirLabel(): Promise<void> {
  return fetchLabel().then(() => {});
}

export function useDataDirLabel(): string {
  const [label, setLabel] = useState(() => cachedLabel ?? "~/.kura");

  useEffect(() => {
    if (cachedLabel) {
      setLabel(cachedLabel);
      return;
    }
    let alive = true;
    void fetchLabel().then((value) => {
      if (alive) setLabel(value);
    });
    return () => {
      alive = false;
    };
  }, []);

  return label;
}
