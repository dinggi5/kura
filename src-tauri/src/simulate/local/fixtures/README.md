# USDC 테스트 바이트코드

로컬 EVM 검증 테스트가 실제 USDC 와 같은 코드 경로(프록시 위임 호출, EIP-712, `ecrecover`)를 타도록 넣은 런타임 바이트코드입니다. 앱 빌드에는 들어가지 않습니다.

- 출처: [circlefin/stablecoin-evm](https://github.com/circlefin/stablecoin-evm) `contracts/v2/FiatTokenV2_2.sol`, `contracts/v1/FiatTokenProxy.sol`, `contracts/util/SignatureChecker.sol` (Apache License 2.0, Copyright Circle Internet Group, Inc.)
- 컴파일: solc 0.6.12, optimizer runs 10000000 (원 저장소 `hardhat.config.ts` 설정). `SignatureChecker` 는 `0x…51c7` 에 둔 것으로 링크했습니다.
- 체인에 배포된 바이트코드와 메타데이터 해시는 다를 수 있습니다.
