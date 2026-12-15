// 지갑 주소별 환영 투어 표시 상태를 localStorage에 보관한다.
// 영속 저장해 투어 도중 앱이 종료돼도 다음 실행에 다시 표시한다.

const key = (address: string) => `kura.welcomePending.${address.toLowerCase()}`;

export function markWelcomePending(address: string): void {
  try {
    localStorage.setItem(key(address), "1");
  } catch {
    // 저장소를 쓸 수 없는 환경에서는 무시한다.
  }
}

export function isWelcomePending(address: string): boolean {
  try {
    return localStorage.getItem(key(address)) === "1";
  } catch {
    return false;
  }
}

export function clearWelcomePending(address: string): void {
  try {
    localStorage.removeItem(key(address));
  } catch {
    /* 무시 */
  }
}
