# LJS 핸드오프

## 지금 하는 것

M15 외부 AI API 사용량 통지 — 끝 (2026-11-30). 캐릭터 OpenAI 호출(눈 판별·시트·굽기·굽기 지시·픽셀 그림)마다 Java `POST /internal/ai/external-api-calls`에 SYSC0017 한 건(`src/usage.rs` ← `app/core/usage.py`, 요청 쿠키로, 기다리지 않음). 대조는 통지만 떼어 정렬·`rspnsMs` 모양만 비교, 기본 `check.sh` 0(122/122). 실제 Java·OpenAI로 bake-hints·pixel-image 통지 행 확인(캐릭터 생성은 굽기 비용으로 생략)

## 다음에 할 것

- 연결 남음: M14 원본 `_bake_one`·`_draw` 같은 수정, 뒤에 `migration.md` "알려진 차이" M14 줄 빼기 (nyangmeong-ai에서 /start)
- 연결 남음: M14 2번 화면 — 크레딧 소진·429 때 [굽기] 502·`굽기 실패 표시 안 함` 로그·`BAKE_FAIL_YN='Y'` 새 행 0, 충전 뒤 다시 구워짐 (LJS)
- 연결 남음: M12 로컬 시험 데이터 정리 — 문의 235·237·238, 작업 810·820·821·822, 캐릭터 621·600·625 (백엔드에서 /start)
- 연결 남음: M9 2번 사유 로그 — 다음 실제 크레딧 소진 때 2번 `/var/log/nyangmeong-character/character_<날짜>.log`에 `OpenAI 429 사유: insufficient_quota` 줄이 `… 실패: RateLimitError` 바로 앞에 나오는지 (LJS)
- 연결 남음: M8 맥 확인 — 맥 터미널에서 `bash setup.sh` → rustup이 없으면 sh.rustup.rs로 설치·`~/.zshrc`에 `~/.cargo/bin` PATH, 끝에 `[완료] 서버 기동`, 두 번째 실행 종료 코드 0. Windows 더블클릭 시 끝에서 창이 멈추는지도 (LJS)
- 연결 남음: M8 백엔드·프론트 `setup.sh`·`setup.bat` 머리 주석 "고칠 때 둘 다" → "셋 다(캐릭터 포함)" (백엔드·프론트 저장소에서 /start)
- 연결 남음: M6 굽기 중 최대 메모리 — 2번에서 `systemctl show nyangmeong-character -p MemoryPeak`·`journalctl -k | grep -i oom` 결과를 `migration.md` "M6 전환 절차" 결과 줄에 (LJS). 2026-11-24 확인: 11-19 재시작 뒤 성공한 굽기가 없어 `MemoryPeak` 41MiB는 굽기 값이 아님 → 새 캐릭터 전체 굽기 뒤 다시 잼
- 연결 남음: M6 아이템 49·51·53 그림 참고 굽기 실패(`BackendError`, Java `GET /internal/ai/items/{n}/bake-image` 또는 아이템 그림 없음 추정). 캐릭터 627·628 전체 굽기에서도 이 셋만 시도돼 같은 실패(0.2초·2회 시도) — 백엔드에서 /start
- 연결 남음: M6 관리자 아이템 등록·전체 굽기 사이트 확인, 1번 `ops/m0.sh character` 스왑 없음 (LJS)
