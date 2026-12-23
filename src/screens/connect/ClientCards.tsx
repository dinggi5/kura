// AI 연결 화면 «다른 앱» 안의 키 없는 연결 안내(기타 MCP 앱).

import { openUrl } from "@tauri-apps/plugin-opener";
import { Bot, Check, Copy, ExternalLink } from "lucide-react";
import { GITHUB_URL } from "@/lib/helpContent";
import { useCopy } from "@/lib/useCopy";
import { t } from "@/lib/i18n";
import { ClientCard, CodeBox, connectEm as em } from "./ConnectPrimitives";

export function OtherClientsCard({
  tempNoPath,
  mcpPath,
}: {
  tempNoPath: boolean;
  mcpPath: string;
}) {
  const [pathCopied, copyPath] = useCopy();

  return (
    <ClientCard
      icon={<Bot size={15} />}
      title={t("키 없이 연결 (기타 MCP 앱)", "Connect without a key (other MCP apps)")}
    >
      {tempNoPath ? (
        <p>
          {t(
            <>
              앱이 임시 위치(디스크 이미지 등)에서 실행 중입니다. Kura를{" "}
              <b className={em}>응용 프로그램</b> 폴더로 옮겨서 실행하면 등록할 경로가 생깁니다.
            </>,
            <>
              The app is running from a temporary location (a disk image, for example). Move Kura to{" "}
              <b className={em}>Applications</b> and open it from there to get a path worth
              registering.
            </>,
          )}
        </p>
      ) : (
        <div className="space-y-3">
          <p>
            {t(
              "키 없이 서버 경로만 등록할 수도 있습니다. 이 길로 붙인 앱에는 AI 예산과 프로젝트 예산이 적용되지 않습니다:",
              "You can also register only the server path without a key. AI and project budgets don't apply to apps connected this way:",
            )}
          </p>
          <CodeBox text={mcpPath} />
          <div className="flex items-center justify-between gap-2">
            <button
              type="button"
              onClick={() => copyPath(mcpPath)}
              className="inline-flex items-center gap-1.5 text-sm text-ink-500 hover:text-ok transition-colors"
            >
              {pathCopied ? <Check size={12} /> : <Copy size={12} />} {t("경로 복사", "Copy path")}
            </button>
            <button
              type="button"
              onClick={() => openUrl(`${GITHUB_URL}#readme`).catch(() => {})}
              className="inline-flex items-center gap-1.5 text-sm text-ink-500 hover:text-ok transition-colors"
            >
              <ExternalLink size={12} /> {t("GitHub 문서", "GitHub docs")}
            </button>
          </div>
        </div>
      )}
    </ClientCard>
  );
}
