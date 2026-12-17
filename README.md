# DMRVN WASM Methodologies

DMRVN 노드가 내려받아 실행할 방법론 소스와 검증된 WASM 패키지입니다.

## WASM 사용

1. 아래 빌드 목록에서 필요한 ID/version의 `manifest.json`, `methodology.wasm`을 받습니다. 기기 검증 방법론만 `device-policy.json`도 받습니다.
2. 승인 Registry/Claim에 고정된 `methodologyHash`와 manifest를 비교하고, 모듈 bytes의 keccak256이 `wasmHash`와 같은지 확인합니다.
3. manifest의 input schema와 ABI에 따라 실행하고 output schema로 결과를 해석합니다.

기존 패키지는 legacy ABI를 유지합니다. 신규 범용 방법론은 `JSON_WASM_V2`를 사용하며 Rust 툴체인은 [`wasm/json-abi/rust-toolchain.toml`](wasm/json-abi/rust-toolchain.toml)에 고정합니다. 신규 ABI는 `memory`, `alloc(length)`, `compute(inputPointer, inputLength)`, `result_len()`, `dealloc(pointer, length)`를 export하고 imports를 허용하지 않습니다. 입력·출력은 UTF-8 JSON 객체이며 manifest의 JSON Schema 2020-12로 검사합니다. 이 실행기와 ABI는 기존 legacy 패키지를 변경하지 않습니다.

현재 ACTIVE Registry에서 방법론별 최신 버전만 표시합니다. 과거 버전 빌드와 패키지는 보관되며, 이미 생성된 Claim은 Claim에 고정된 버전과 hash를 계속 사용합니다. README 목록은 `readme-methodologies.json`의 Registry 확인 결과를 사용하며, 신규 버전의 활성화·비활성화 후 해당 파일을 함께 갱신해야 합니다.

현재 JSON ABI 패키지:

| 방법론 | JSON 입력 예 | JSON 출력 예 | 의미 |
|---|---|---|---|
| PET 2003/v3 | `{"petBottleCount":3}` | `{"estimated_co2e":{"value":"60","unit":"gCO2e","scale":0}}` | 통합 시험용 계수이며 실제 재활용이나 공식 감축량 증명이 아님 |
| 텀블러 2001/v10 | Evidence `inputs`: 인증서와 서명된 이벤트 배열 (`items`); `requestedAmountsMl` 없음 | `verdict`, `verifiedWaterMl`, 감축량 객체 | 환산 거리 160, 허용 거리 200, 측정 쌍당 물량 상한 500 mL를 WASM 정책에 포함한 시험용 방법론 |
| 태양광 2004/v2 | 측정 배열, 배출계수, 프로젝트 배출량 | 기준선·프로젝트 배출량·순감축량 객체와 측정 건수 | JSON 입출력 통합 시험용이며 승인된 탄소 방법론이 아님 |

| 샘플 | 입력 | 검증 | 결과 |
|---|---|---|---|
| PET 1003 / 2003/v3 | `petBottleCount=3` (1..100000) | JSON Schema 입력 검증: 파트너 신고 입력 | `estimated_co2e=60 gCO2e` |
| 텀블러 1001 / 2001/v10 | 인증서와 서명 기기 이벤트 (`items`); `requestedAmountsMl` 없이 `distance`에서 물량 계산 | WASM 인증서·기기 서명·모델·거리 검증 + JSON ABI v2 | `verifiedWaterMl` 및 `carbonReducedMgCO2e` |
| 태양광 1004 / 2004/v2 | 발전량 측정 2건과 시험용 배출값 | JSON Schema 입력 검증 + JSON ABI v2 | 기준선 `450.1125`, 순감축량 `440.1125` tCO2e 시험 객체 |

v10 입력 예시 (서명과 인증서는 설명을 위해 축약):

```json
{
  "certificateDerBase64": "<X.509 DER certificate Base64>",
  "items": [
    {
      "certHash": "<certificate DER SHA-256 hex>",
      "counter": 410000,
      "model": "RF-ST-FL-002",
      "payload": { "timeStamp": "ea07040f0b3100", "elapsedTick": 410000, "distance": 0 },
      "signatureDerBase64": "<device signature DER Base64>"
    },
    {
      "certHash": "<same certificate hash>",
      "counter": 410001,
      "model": "RF-ST-FL-002",
      "payload": { "timeStamp": "ea07040f0b3101", "elapsedTick": 410001, "distance": 80 },
      "signatureDerBase64": "<device signature DER Base64>"
    },
    {
      "certHash": "<same certificate hash>",
      "counter": 410002,
      "model": "RF-ST-FL-002",
      "payload": { "timeStamp": "ea07040f0b3102", "elapsedTick": 410002, "distance": 0 },
      "signatureDerBase64": "<device signature DER Base64>"
    },
    {
      "certHash": "<same certificate hash>",
      "counter": 410003,
      "model": "RF-ST-FL-002",
      "payload": { "timeStamp": "ea07040f0b3103", "elapsedTick": 410003, "distance": 120 },
      "signatureDerBase64": "<device signature DER Base64>"
    }
  ]
}
```

위 값은 형식 설명용이며 실제 유효 서명이 아닙니다. v10은 각 원본 `distance`에서 뚜껑 높이 37 mm를 빼고 음수는 0으로 처리한 보정거리로 검증·환산합니다. 보정거리 200 mm까지 허용하고, 160 mm를 500 mL로 환산하며 측정 쌍당 최대 500 mL입니다. 한 쌍은 입력 순서와 무관하게 보정거리 0인 기준 이벤트와 양수인 측정 이벤트 하나로 구성됩니다. 위 거리 80과 120은 보정 후 43 mm와 83 mm이므로 합계 `verifiedWaterMl=393`, 감축량 `0 mgCO2e`입니다. counter와 `(timeStamp, elapsedTick)`은 증가 순서를 요구하지 않고 중복만 거부합니다. 인증서는 모든 이벤트 timestamp를 포함하는 유효기간이어야 합니다. 텀블러 v10의 `device-policy.json`은 WASM에 포함되며 해당 정책 변경은 `wasmHash`에 반영됩니다. 계수는 시험용이며 공식 탄소크레딧 인증이나 실제 텀블러 사용을 증명하지 않습니다. PET도 시험용 `count × 20`으로 실제 폐기·재활용을 증명하지 않습니다. v10 입력에는 `requestedAmountsMl`이 없고, v9 이전 패키지는 기존 Claim 호환성을 위해 보존합니다. 요약 및 자동 생성 카탈로그에는 방법론별 최신 ACTIVE 버전 하나만 표시합니다.

GitHub 빌드 성공만으로 Registry 승인을 뜻하지 않습니다. README 선택 목록은 Firestore `ACTIVE` Registry 확인에 맞춰 갱신해야 합니다. 새 요청은 활동의 기본 포인터를 따르며, 이미 만들어진 Claim은 **Claim에 고정된 버전·hash**를 사용합니다. 최신 ACTIVE 버전과 현재 기본 포인터는 서로 다를 수 있습니다.

## 검증된 빌드

<!-- builds:start -->
검증 시각: 2026-12-17T08:28:21.618Z (UTC)
소스 커밋: `18bd8f43f8d1672c48ebb4fe72b07dcd7185c1a4` · Node v22.23.5
[GitHub Actions 실행 기록](https://github.com/RecycleFarm/dmrvn-methodologies/actions/runs/50009252828)
[기계 판독용 catalog.json](builds/catalog.json)

| 방법론 | 활동 | WASM | manifest | 정책 | 빌드 정보 |
|---|---|---|---|---|---|
| 2001/v10 | 1001 | [411504 bytes](builds/tumbler/2001-v10/methodology.wasm) | [JSON](builds/tumbler/2001-v10/manifest.json) | Not required (declared inputs) | [rustc rustc 1.85.1 (4eb161250 2025-03-15), 7 vectors](builds/tumbler/2001-v10/build-info.json) |
| 2003/v3 | 1003 | [89544 bytes](builds/pet/2003-v3/methodology.wasm) | [JSON](builds/pet/2003-v3/manifest.json) | Not required (declared inputs) | [rustc rustc 1.85.1 (4eb161250 2025-03-15), 2 vectors](builds/pet/2003-v3/build-info.json) |
| 2004/v2 | 1004 | [108215 bytes](builds/solar/2004-v2/methodology.wasm) | [JSON](builds/solar/2004-v2/manifest.json) | Not required (declared inputs) | [rustc rustc 1.85.1 (4eb161250 2025-03-15), 2 vectors](builds/solar/2004-v2/build-info.json) |

### 2001/v10

- wasmHash: `0xed721b1588d23d6f86af5a2274debbca80bab7ba3d3af9af9ccf2cdf19e02b89`
- methodologyHash: `0x49bb0ad4db1edfdfd51967d0bd3ec0049c8b9f13cf6a739f6eb2819776c41650`

### 2003/v3

- wasmHash: `0x8d7b604b5b02a30d6dda9927ec9657bb28fbccf15850958d6cdb20f3dd696b53`
- methodologyHash: `0x4aff2b393d0d4d9fd4e4144845a4ad4058ad693115ce8643310ae81144578370`

### 2004/v2

- wasmHash: `0x6c501cf75708c5116a51f7e064c62b7d7a2d08f95e2e22742211ba992b9450a8`
- methodologyHash: `0xae7b574f9f78c830ebbe407b51ad1b384b94ab10173dc651decdb5121792307c`
<!-- builds:end -->

## 수정·검증

legacy ABI 방법론은 `methodologies/<분류>/<ID>-v<version>/`에 `definition.json`, `methodology.wat`, `vectors.json`을 둡니다. 신규 JSON ABI 방법론은 같은 디렉터리에 `definition.json`, `vectors.json`, `package-config.json`과 독립 `wasm/` Cargo crate를 둡니다. `package-config.json`은 `JSON_WASM_V2` 런타임과 crate 디렉터리를 지정하고, crate는 공용 ABI 매크로를 호출해 자기 계산 함수만 연결합니다. 새 방법론은 공용 Rust 런타임·빌더에 방법론 이름이나 계산 분기를 추가하지 않습니다. 새 입력·출력은 JSON Schema로 정의하고 Rust 계산 함수에서 JSON을 직접 파싱·생성합니다. 신규/폐기 버전이 Registry에서 활성 상태로 바뀌면 `readme-methodologies.json`을 함께 갱신합니다. 이전 Claim 실행에 필요한 기존 빌드 산출물은 삭제하지 않습니다.

```bash
npm run setup:wasm
npm ci --ignore-scripts
npm test
npm run verify:all
npm run verify:reproducible
```

`ai-workspace`에서 PET·태양광·텀블러를 서버리스/Attestor와 함께 검증할 때는 패키지를 다시 빌드한 뒤 `npm run sync:workspace-fixtures`를 실행합니다. 이 명령은 검증된 `manifest.json`, `methodology.wasm`, `vectors.json`을 복사하고, 기기 서명 정책이 있는 텀블러 패키지는 `device-policy.json`도 함께 복사합니다. 배포·Registry 등록은 하지 않습니다. CI나 리뷰 전에는 `npm run verify:workspace-fixtures`로 복사본의 바이트·버전 일치를 확인합니다. downstream 테스트는 Claim에 고정된 방법론 버전과 WASM hash가 정확히 일치하는지 검증합니다.

JSON ABI용 Rust 버전은 `rust-toolchain.toml`이 단일 기준입니다. `npm run setup:wasm`은 npm 패키지 설치 전에도 실행할 수 있으며, 해당 Rust 버전과 WASM 타깃만 준비합니다. 빌드는 PATH의 임의 Cargo 대신 pin된 Cargo/Rustc를 선택하며 lockfile을 강제합니다. 툴체인이나 WASM 타깃이 없거나 버전이 다르면 필요한 조치를 오류로 표시합니다. Cargo 의존성 캐시와 빌드 산출물은 기본적으로 저장소의 무시되는 경로에 둡니다. `CARGO_HOME`과 target 경로는 Rust 출력에서 고정 경로로 remap하며, 빌드기가 로컬 경로 누출을 검사합니다. 따라서 셸별 캐시·target 위치가 WASM bytes나 `wasmHash`에 영향을 주지 않아야 합니다. 의도적인 캐시 경로 변경은 `DMRVN_CARGO_HOME`, 격리 빌드 디렉터리는 `DMRVN_WASM_TARGET_DIR`로 지정할 수 있습니다.

`npm run verify:all`은 legacy ABI와 JSON ABI 패키지를 모두 빌드하고 검증합니다. `npm run build:json`과 `npm run verify:json`은 JSON ABI만 따로 빌드하거나 기존 산출물을 검사할 때 사용할 수 있습니다. GitHub Actions도 같은 pin과 WASM 타깃을 설치한 뒤 테스트, 전체 검증, 재현성 검증을 실행합니다. 기본 브랜치에서 성공하면 `builds/`와 이 목록을 자동 커밋합니다. PR은 검증만 합니다. `wasmHash`는 bytes의 keccak256, `methodologyHash`는 manifest의 정렬 JSON/JCS 허용 부분집합 keccak256입니다. 상세 검증 근거는 [VALIDATION.md](VALIDATION.md)를 참고합니다.
