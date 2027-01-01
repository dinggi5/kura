import type { AddressSource, SimilarMatch } from "@/lib/types";
import { t } from "@/lib/i18n";

const sources: Record<AddressSource, string> = {
  account: t("내 계정", "My account"),
  vault: t("내 금고", "My vault"),
  trusted: t("신뢰 주소", "Trusted address"),
  payment: t("이전 결제", "Past payment"),
  send: t("이전 송금", "Past transfer"),
};

function Address({ value, other }: { value: string; other?: string }) {
  return (
    <dd dir="ltr" className="font-mono text-sm break-all text-ink-900 select-text">
      {Array.from(value, (char, i) =>
        other && char.toLowerCase() !== other[i]?.toLowerCase()
          ? <span key={i} className="bg-danger-tint text-danger font-semibold">{char}</span>
          : char,
      )}
    </dd>
  );
}

export function SimilarAddressAlert({
  address, matches, unreadable, confirmed, onConfirm, disabled,
}: {
  address: string;
  matches: SimilarMatch[];
  unreadable: boolean;
  confirmed: boolean;
  onConfirm: (value: boolean) => void;
  disabled?: boolean;
}) {
  if (!matches.length && !unreadable) return null;
  const recipient = t("받는 주소", "Recipient address");
  return (
    <section className="space-y-3 rounded-[var(--radius-card)] border border-line bg-bg p-4 text-sm">
      {!!matches.length && (
        <p className="font-medium text-danger">
          {t("기존 주소와 비슷합니다. 다른 글자를 확인하십시오.", "This looks like a known address. Check the highlighted characters.")}
        </p>
      )}
      {unreadable && (
        <p className="text-danger">
          {t("기존 주소를 모두 불러오지 못했습니다. 받는 사람에게 주소를 직접 확인하십시오.",
            "Some saved addresses couldn't be checked. Verify the full address with the recipient.")}
        </p>
      )}
      {matches.map((match) => (
        <dl key={match.address} className="space-y-1 text-ink-500">
          <dt className="break-all">
            {sources[match.source]}{match.label && <> · <bdi>{match.label}</bdi></>}
          </dt>
          <Address value={match.address} other={address} />
          <dt className="pt-1">{recipient}</dt>
          <Address value={address} other={match.address} />
        </dl>
      ))}
      {!matches.length && <dl><dt className="text-ink-500">{recipient}</dt><Address value={address} /></dl>}
      <label className="flex items-start gap-2 text-ink-900 cursor-pointer">
        <input type="checkbox" required checked={confirmed} disabled={disabled}
          onChange={(e) => onConfirm(e.target.checked)} className="mt-0.5 shrink-0 accent-ok" />
        {t("받는 주소 전체를 대조해 확인했습니다.", "I checked the full recipient address character by character.")}
      </label>
    </section>
  );
}
