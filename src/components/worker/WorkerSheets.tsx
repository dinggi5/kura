// 명령 바와 자동화 현황에서 여는 시트 호스트(규칙 · 예산).

import { AnimatePresence } from "framer-motion";
import type { HomeCommandController } from "@/screens/wallet/useHomeCommand";
import type { WorkerController } from "@/screens/wallet/useWorker";
import { WorkerBudgetSheet } from "./WorkerBudgetSheet";
import { WorkerRuleSheet } from "./WorkerRuleSheet";

export function WorkerSheets({ command, worker, chainId }: {
  command: HomeCommandController;
  worker: WorkerController;
  chainId: number;
}) {
  const { sheet, closeSheet } = command;
  return (
    <AnimatePresence>
      {sheet?.kind === "rule" && (
        <WorkerRuleSheet
          key={`rule:${sheet.rule?.id ?? ""}:${sheet.serviceId ?? ""}`}
          rule={sheet.rule}
          serviceId={sheet.serviceId}
          runAfterSave={sheet.runAfterSave}
          services={worker.services}
          chainId={chainId}
          lastRule={Boolean(sheet.rule) && worker.rules?.rules.length === 1}
          onSaved={(saved) => {
            void worker.reload();
            if (saved?.trigger.kind === "manual" && sheet.runAfterSave) void worker.run(saved);
          }}
          onClose={closeSheet}
        />
      )}
      {sheet?.kind === "budget" && worker.status && (
        <WorkerBudgetSheet key="budget" status={worker.status} onClose={closeSheet} onChanged={() => void worker.reload()} />
      )}
    </AnimatePresence>
  );
}
