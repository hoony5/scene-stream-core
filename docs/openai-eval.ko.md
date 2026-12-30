# OpenAI 모델 A/B 평가 (한국어)

## 검증 범위 · 2026-12-30

실제 Rust SQLite recorder로 합성 씬 120개 노드의 전체 상태와 증분 패치를 각각 기록합니다. 변경 밀도 1%, 10%, 100%에서 각각 4개 과업(총 12쌍, 24개의 recorder 실행)을 고정 시드로 생성했습니다. 네 후보 중 기준에 맞는 노드 ID를 선택하는 과업이며 동점은 가장 작은 ID로 판정합니다. 모델 출력과 무관하게 입력 fixture에서 기대값을 계산하고 SQLite 상태/이벤트 보존 및 양쪽 projection 해시 일치를 검증했습니다.

| 변경 밀도 | Full API 요청 본문 평균 B | Patch 평균 B | 감소율 |
| --- | ---: | ---: | ---: |
| 1% | 8,231 | 3,776 | 54.13% |
| 10% | 8,235 | 4,194 | 49.07% |
| 100% | 8,251 | 8,255 | -0.05% |

위 수치는 직렬화된 HTTP JSON 요청 본문 바이트이며 API 토큰, 화면 이미지, 모델 품질 또는 비용 절감률이 아닙니다. 변경량이 크면 이점이 사라집니다. 24/24 로컬 recorder 검증 통과. 실제 모델의 성공률·토큰·비용은 **미측정**입니다. 공개 원장은 API 호출 없는 [사전 검증](openai-eval-preflight.json)입니다.

## 재현

```sh
python scripts/setup.py --backend sqlite
python scripts/benchmark_openai.py target/setup/sqlite/scene-stream --output target/openai-preflight.json
```

Windows에서는 실행 파일 경로 끝에 `.exe`를 붙입니다. 필요하면 실제 setup 출력의 실행 파일 경로를 이용하십시오. Python 표준 라이브러리만 사용합니다. 결과 파일은 신규 경로여야 합니다.

실제 API 평가를 원하는 경우에만 환경변수 `OPENAI_API_KEY`를 안전하게 설정한 뒤 실행합니다.

```sh
python scripts/benchmark_openai.py target/setup/sqlite/scene-stream --output target/openai-live.json --live
```

동일 모델(gpt-5.6-luna), 동일 기준·출력 스키마, 12쌍(24회), full/patch 순서 교차, 최대 출력 128토큰. 사용량이 없거나 응답 모델이 다르면 중단하고 자동 재시도하지 않습니다. 요청 예상 비용은 보수적 로컬 가드 약 USD 0.02621(가드 최대 USD 0.25)이며 공급자의 실제 과금 상한이나 실측값은 아닙니다. 비용은 응답 usage와 [공식 표준 단가](https://developers.openai.com/api/docs/models/gpt-5.6-luna)를 이용한 추정액이며 영수증과 다를 수 있습니다. 실행 전 단가·모델 접근 가능 여부를 확인하십시오. API 키는 저장하거나 출력하지 않고 실제 사용자 화면·음성·파일은 전송하지 않습니다.

부분 실행은 완성된 쌍과 사용량 측정 쌍을 별도로 기록하고 미측정 토큰·비용은 null로 남깁니다. 모델 성공률은 실제 실행이 완료되면 실측 분모와 함께 보고하십시오. 사전 검증 결과로 모델 성공률을 주장하지 않습니다.
