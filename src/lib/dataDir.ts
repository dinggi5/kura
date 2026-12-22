// 활성 데이터 폴더 짧은 경로(`~/.kura` 또는 기존 설치 `~/.jigap`) 조회 훅.

import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

let cachedLabel: string | null = null;

export function useDataDirLabel(): string {
  const [label, setLabel] = useState(() => cachedLabel ?? "~/.kura");

  useEffect(() => {
    if (cachedLabel) return;
    let alive = true;
    invoke<string>("get_data_dir_label")
      .then((value) => {
        if (value) cachedLabel = value;
        if (alive && value) setLabel(value);
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, []);

  return label;
}
