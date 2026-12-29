#!/bin/sh
# Imitates an agent TUI at work, for CPU and memory measurements: about 10 frames a second, each redrawing a
# three line status area in place (spinner, progress bar, hint), with a new line of "work" scrolling in above it
# every third frame. The output depends only on the frame number, so two runs write the same bytes. Runs until killed.

trap 'printf "\033[?25h\033[0m\n"; exit 0' INT TERM HUP

frame=0
entry=0

log_line() {
  entry=$((entry + 1))
  case $((entry % 6)) in
    0) printf '\033[32m+\033[0m \033[1mแก้ไขไฟล์\033[0m src/main/pty/data-pump.ts \033[2m(+%d -%d)\033[0m\n' $((entry % 37)) $((entry % 11)) ;;
    1) printf '\033[36m>\033[0m อ่านไฟล์ที่เกี่ยวข้องแล้ว \033[38;5;244m%d บรรทัด\033[0m\n' $((entry * 13 % 900)) ;;
    2) printf '  \033[38;2;143;207;143mPASS\033[0m tests/unit/batch-%d.test.ts \033[2m%d ms\033[0m\n' "$entry" $((entry * 7 % 250)) ;;
    3) printf '\033[33m!\033[0m สระและวรรณยุกต์ ป้า น้ำ ผึ้ง กิ่ง ที่นี่ ต้องอยู่ถูกตำแหน่ง\n' ;;
    4) printf '\033[35m*\033[0m const \033[34mtotal\033[0m = items.length + \033[31m%d\033[0m; \033[2m// สรุปผล\033[0m\n' "$entry" ;;
    5) printf '\033[48;5;236m diff \033[0m \033[31m- เก่า %d\033[0m \033[32m+ ใหม่ %d\033[0m\n' "$entry" $((entry + 1)) ;;
  esac
}

status_area() {
  case $((frame % 10)) in
    0) spin='⠋' ;; 1) spin='⠙' ;; 2) spin='⠹' ;; 3) spin='⠸' ;; 4) spin='⠼' ;;
    5) spin='⠴' ;; 6) spin='⠦' ;; 7) spin='⠧' ;; 8) spin='⠇' ;; 9) spin='⠏' ;;
  esac
  case $((frame / 5 % 10)) in
    0) bar='█░░░░░░░░░' ;; 1) bar='██░░░░░░░░' ;; 2) bar='███░░░░░░░' ;; 3) bar='████░░░░░░' ;;
    4) bar='█████░░░░░' ;; 5) bar='██████░░░░' ;; 6) bar='███████░░░' ;; 7) bar='████████░░' ;;
    8) bar='█████████░' ;; 9) bar='██████████' ;;
  esac
  printf '\033[38;5;208m%s\033[0m \033[1mกำลังทำงาน…\033[0m \033[2m(%d วินาที · esc เพื่อหยุด)\033[0m\n' "$spin" $((frame / 10))
  printf '  \033[36m%s\033[0m\033[30G\033[2mโทเค็น %d\033[0m\n' "$bar" $((frame * 17 % 100000))
  printf '\033[2m  ? พิมพ์คำถามเพิ่มเติมได้ที่นี่\033[0m\n'
}

printf '\033[?25l\033[1marctri bench\033[0m งานจำลอง\n'
status_area
while :; do
  frame=$((frame + 1))
  # synchronized output, as agent CLIs do: up to the top of the status area, clear it, draw again
  printf '\033[?2026h\033[3A\r\033[J'
  [ $((frame % 3)) -eq 0 ] && log_line
  status_area
  printf '\033[?2026l'
  sleep 0.1
done
