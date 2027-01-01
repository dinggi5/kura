import { useEffect, useState } from "react";
import type { SimulationPreview } from "./types";
import { useReviewQuery } from "./useReviewQuery";

export type SendIntent = {
  token: string; tokenAddress: string | null; to: string; amount: string; chainId: number; account: number;
};
type PreviewInput =
  | { id: string; requestDigest: string }
  | (SendIntent & { addressReviewId: string });

export function simulationExpired(preview: SimulationPreview) {
  const age = Date.now() - preview.checkedAt * 1000;
  return !Number.isFinite(age) || age < -5_000 || age >= 30_000;
}

export function useSimulation(input: PreviewInput | null, scope = "") {
  const command = input && "id" in input ? "preview_payment" : "preview_send";
  const query = useReviewQuery<SimulationPreview>(command, input, scope);
  const simulation = query.data;
  const [, tick] = useState(0);
  useEffect(() => {
    if (!simulation || simulation.status !== "ok") return;
    const update = () => tick((n) => n + 1);
    const ms = simulation.checkedAt * 1000 + 30_000 - Date.now();
    const timer = setTimeout(update, Math.max(0, ms));
    window.addEventListener("focus", update);
    document.addEventListener("visibilitychange", update);
    return () => {
      clearTimeout(timer);
      window.removeEventListener("focus", update);
      document.removeEventListener("visibilitychange", update);
    };
  }, [simulation]);
  const simExpired = simulation?.status === "ok" && simulationExpired(simulation);
  return {
    simulation, simExpired, loading: query.loading, error: query.error,
    refresh: query.refresh,
    canSubmit: () => simulation?.status === "ok" && !simulationExpired(simulation),
  };
}
