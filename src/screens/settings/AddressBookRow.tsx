// 주소록 한 줄 — 이름 고치기, 신뢰 철회(비밀번호), 이름만 있는 주소 지우기.

import { useState } from "react";
import { Pencil, ShieldCheck, Trash2 } from "lucide-react";
import { cn } from "@/lib/cn";
import { shortenAddress } from "@/lib/format";
import { t } from "@/lib/i18n";
import { inputBase } from "@/components/ui";

export type RowMode = "view" | "edit" | "confirm";

export function AddressBookRow({
  addr, name, trusted, chainName, mode, busy, actionRef,
  onEdit, onSaveName, onAskRemove, onConfirmRemove, onCancel,
}: {
  addr: string;
  name: string | null;
  trusted: boolean;
  chainName: string;
  mode: RowMode;
  busy: boolean;
  actionRef: (el: HTMLButtonElement | null) => void;
  onEdit: () => void;
  onSaveName: (name: string) => void;
  onAskRemove: () => void;
  onConfirmRemove: () => void;
  onCancel: () => void;
}) {
  const iconBtn = "shrink-0 p-1.5 rounded-[var(--radius-control)] text-ink-500 transition-colors disabled:opacity-45";
  const label = name ?? shortenAddress(addr);

  if (mode === "edit") {
    return <EditRow addr={addr} name={name} busy={busy} onSave={onSaveName} onCancel={onCancel} />;
  }

  return (
    <li
      className={cn("flex items-center justify-between gap-2 rounded-[var(--radius-control)] px-2.5 py-2 hover:bg-surface transition-colors",
        mode === "confirm" && "flex-col items-stretch bg-surface")}
    >
      <span className="min-w-0 flex flex-col">
        <span className="flex items-center gap-1.5 text-sm text-ink-900">
          <bdi className="truncate">{label}</bdi>
          {trusted && (
            <ShieldCheck size={13} className="shrink-0 text-ok" aria-label={t("신뢰 주소", "Trusted")} />
          )}
        </span>
        {(name || mode === "confirm") && (
          <span dir="ltr" className="num font-mono text-sm break-all text-ink-500 select-text" title={addr}>
            {mode === "confirm" ? addr : shortenAddress(addr)}
          </span>
        )}
      </span>
      {mode === "confirm" ? (
        <span className="flex items-center justify-end gap-2.5">
          <span className="text-sm text-ink-500">
            {trusted ? t("신뢰를 철회하시겠습니까?", "Remove trust?") : t("주소록에서 지우시겠습니까?", "Delete from address book?")}
          </span>
          <button
            type="button"
            disabled={busy}
            aria-label={trusted
              ? t(`${chainName} 신뢰 주소 ${addr} 철회 확인`, `Confirm removal of ${addr} on ${chainName}`)
              : t(`${addr} 주소록에서 지우기 확인`, `Confirm deleting ${addr}`)}
            onClick={onConfirmRemove}
            className="text-sm font-medium text-danger hover:underline disabled:opacity-45"
          >
            {trusted ? t("철회", "Remove") : t("지우기", "Delete")}
          </button>
          <button type="button" autoFocus onClick={onCancel} className="text-sm text-ink-500 hover:underline">
            {t("취소", "Cancel")}
          </button>
        </span>
      ) : (
        <span className="shrink-0 flex items-center">
          <button
            type="button"
            disabled={busy}
            onClick={onEdit}
            aria-label={t(`${addr} 이름 고치기`, `Rename ${addr}`)}
            title={t("이름 고치기", "Rename")}
            className={cn(iconBtn, "hover:text-ink-900")}
          >
            <Pencil size={14} />
          </button>
          <button
            ref={actionRef}
            type="button"
            disabled={busy}
            onClick={onAskRemove}
            aria-label={trusted
              ? t(`${chainName} 신뢰 주소 ${addr} 철회`, `Remove ${addr} on ${chainName}`)
              : t(`${addr} 주소록에서 지우기`, `Delete ${addr}`)}
            title={trusted ? t("신뢰 철회", "Remove trust") : t("주소록에서 지우기", "Delete")}
            className={cn(iconBtn, "hover:text-danger")}
          >
            <Trash2 size={14} />
          </button>
        </span>
      )}
    </li>
  );
}

// 편집에 들어갈 때마다 새로 마운트해 지난 입력이 남지 않고 최신 이름에서 시작한다.
function EditRow({ addr, name, busy, onSave, onCancel }: {
  addr: string;
  name: string | null;
  busy: boolean;
  onSave: (name: string) => void;
  onCancel: () => void;
}) {
  const [draft, setDraft] = useState(name ?? "");
  return (
    <li className="flex flex-col gap-2 rounded-[var(--radius-control)] px-2.5 py-2 bg-surface">
      <span dir="ltr" className="num font-mono text-sm break-all text-ink-500 select-text">{addr}</span>
      <form
        className="flex items-center gap-2"
        onSubmit={(e) => {
          e.preventDefault();
          onSave(draft);
        }}
      >
        <input
          autoFocus
          value={draft}
          maxLength={24}
          onChange={(e) => setDraft(e.target.value)}
          placeholder={t("이름", "Name")}
          aria-label={t(`${addr} 이름`, `Name for ${addr}`)}
          className={cn(inputBase, "h-9 text-sm")}
        />
        <button type="submit" disabled={busy} className="shrink-0 text-sm font-medium text-ok hover:underline disabled:opacity-45">
          {t("저장", "Save")}
        </button>
        <button type="button" onClick={onCancel} className="shrink-0 text-sm text-ink-500 hover:underline">
          {t("취소", "Cancel")}
        </button>
      </form>
    </li>
  );
}
