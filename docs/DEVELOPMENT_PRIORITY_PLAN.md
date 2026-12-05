# BAFT-TUNNEL — برنامه اولویت‌بندی ادامه توسعه

تاریخ بازبینی: 2026-12-02 (نسخه اول: 2026-11-30)
مبنای محصول: نسخه منتشرشده v0.5.0 (`Cargo.toml` = `0.5.0`؛ تگ annotated `v0.5.0` روی `aa6cb43`)؛ `v0.6.0` فقط هدف برنامه‌ریزی است و منتشر نشده.
مأموریت اجرایی: [Issue #543 — M06 Operational Readiness & Trustworthy Dataplane](https://github.com/zarkmakerburg/BAFT-TUNNEL/issues/543)
مبنای وضعیت این برنامه: `main` در بازبینی 2026-12-05 با SHA `64f519d378509c52d3f47ae6db16ff0aa50f5c9c` (ادغام PRهای امنیتی #614 و #613). baselineهای `6fac916`، `e3083b6` و `dbdd453` تاریخی‌اند و دیگر مبنای وضعیت زنده نیستند. عامل موظف است پیش از هر اقدام SHA زنده را دوباره بررسی کند. baselineهای `e3083b6` و `dbdd453` تاریخی‌اند و دیگر مبنای وضعیت زنده نیستند. عامل موظف است پیش از هر اقدام SHA زنده را دوباره بررسی کند.

## تصمیم راهبردی

اولویت این چرخه افزایش تعداد قابلیت‌ها نیست؛ هدف، تبدیل مسیر موجود به یک تجربه قابل‌اعتماد برای اپراتور است: نصب، اتصال دو سرور، ساخت تونل، انتقال داده، مشاهده وضعیت درست، و بازیابی پس از خطا. شواهد CI، شبیه‌سازی، LAB دو‌سروری، ممیزی مستقل و Production باید جدا ثبت شوند.

## وضعیت همگام‌شده با v0.5.0 و main (2026-12-02)

این بخش فرض‌های تاریخ‌دار نسخه 2026-11-30 را اصلاح می‌کند. وضعیت زنده فقط از Issue #2 و `docs/PRODUCT_ROADMAP.md` خوانده می‌شود؛ جدول زیر عکس یک لحظه است.

| مورد | وضعیت واقعی در 2026-12-02 | معنا برای این برنامه |
|---|---|---|
| main | `64f519d378509c52d3f47ae6db16ff0aa50f5c9c`؛ شاخه protected | چهار اجرای push روی همین SHA: phase0، phase1-rust، Same-SHA package/signature و CodSpeed همگی SUCCESS؛ runها در §9.16 Roadmap ثبت شده‌اند |
| نسخه | `v0.5.0` آخرین release (تگ روی `aa6cb43`) و `Cargo.toml` = `0.5.0` | `v0.6.0` فقط هدف برنامه‌ریزی است؛ هیچ release جدیدی از این checkpoint نتیجه نمی‌شود |
| امنیت وابستگی | #614 (`snow 0.9.7` برای رفع `RUSTSEC-2026-0626`) merged؛ #613 (`observe::last_bidirectional`) نیز merged | مانع قبلی audit از main رفع شده؛ وضعیت هر PR باز باید با CI همان head سنجیده شود |
| صحت زمان/شواهد | #610 (future-dated health → unknown) merged؛ #611/#607/#609/#612 هنوز open | موارد باز مستقل‌اند و تا merge/CI دقیقاً همان وضعیت باز را دارند |
| UDP status/counters | #620–#623 merged؛ publisher status، frozen-sample refusal و counter truthfulness در main هستند | رفتار افزایشی است؛ UDP همچنان Preview، Direct-only و opt-in است و path performance را اثبات نمی‌کند |
| heavy-loss harness | #625 و #626 merged؛ arm تزریق heavy-loss و اصلاح quoting در `lab/trusted/phase1-transport-health.sh` روی main است | وجود harness و CI سبز، اجرای واقعی این arm روی دو میزبان نیست؛ نتیجه LAB برای این سناریو **UNKNOWN (NOT VERIFIED)** |
| Fleet | #445 باز؛ stack باید با main زنده reconcile شود و recovery gap خودش را ببندد | پیش از پذیرش، mergeability و تست اختصاصی Fleet دوباره بررسی شود |
| LAB CRL | هشدار انقضای حدود 2026-12-01 گذشته؛ وضعیت زنده دو میزبان **UNKNOWN (NOT VERIFIED)** | در این بازبینی هیچ SSH یا تغییری روی میزبان انجام نشد؛ renewal/push فقط با مجوز task-specific |

## اولویت صفر — سلامت پیش‌نیازهای LAB (فوری و مسدودکننده)

- وضعیت و زمان انقضای CRL دو میزبان LAB را از روش مستند و بدون افشای اسرار بررسی کن.
- در آخرین checkpoint هشدار انقضای CRL حوالی 2026-12-01 ثبت شده است؛ آن پنجره اکنون (2026-12-02) گذشته و وضعیت زنده هر دو میزبان تا انجام بررسی مستند **UNKNOWN (NOT VERIFIED)** است.
- اگر تمدید لازم است، قبل از renew/push/SSH یا هر تغییر روی میزبان توقف کن و مجوز مشخص مالک برای همان عملیات را بگیر.
- تا زمان رفع مانع، فقط کارهای امن و بدون تغییر میزبان را ادامه بده.

معیار تکمیل: هر دو میزبان `crl_state=ok` را گزارش کنند و شواهد در Issue #2 ثبت شود؛ این عملیات بدون مجوز task-specific مجاز نیست.

## اولویت ۱ — پذیرش مسیر اصلی محصول (Core Path)

هدف: نصب تمیز، اتصال دو سرور، ساخت تونل و انتقال واقعی داده با بازیابی قابل پیش‌بینی.

- ممیزی نصب روی Ubuntu 22.04 و Linux x86_64 و تطبیق نسخه بسته با باینری تست‌شده
- بررسی Pair/Connect و ساخت/مدیریت تونل
- تست TCP و UDP اختیاری Direct
- قطع/اتصال مجدد، timeout، خطاهای احراز هویت و recovery
- تشخیص دقیق وضعیت‌های Connected، Degraded، Stale، Unavailable و Unknown
- ثبت شواهد با SHA دقیق کد و artifact

معیار تکمیل: مسیر end-to-end تکرارپذیر با شواهد روشن؛ تست CI یا شبیه‌سازی به‌تنهایی معادل پذیرش دو‌سروری نیست.

## اولویت ۲ — تکمیل گردش‌کار اپراتوری React

به ترتیب وابستگی:

1. نمایش و مدیریت PKI، certificate و CRL با مرزبندی امن — گام ثبت/بازیابی CSR، فرمان امضای آفلاین و نصب مجموعهٔ گواهی در ویزارد React اضافه شد (۲۰۲۶-۱۲-۰۱)؛ شاهد آن تست واحد، typecheck و i18n است، نه مرورگر یا LAB.
2. Add Server واقعی از enrollment تا امضای CA، pairing و recovery
3. کنترل‌های UDP و نمایش صادقانه محدودیت‌ها و وضعیت‌ها
4. Backup/Restore با بررسی صحت و بازیابی
5. Update/Rollback با کنترل نسخه و مسیر بازگشت

الزامات: حفظ احراز هویت Agent و trust boundary، build ایستا بدون Node runtime روی سرور، فارسی RTL و انگلیسی LTR، دسترس‌پذیری، و عدم نمایش داده ساختگی.

معیار تکمیل: تست API-to-UI و رفتار واقعی؛ ظاهر یا screenshot به‌تنهایی پذیرش نیست.

## اولویت ۳ — اندازه‌گیری واقعی Dataplane

- بخش «قابل مشاهده بودن» این اولویت در `v0.5.0` تحویل شد: `udp.json` و عضو `udp` در `GET /v1/status` با `configured`/`available`/`state` و شمارنده‌های drop (ADR-0046 decision 19). این تحویل هیچ عدد مسیر واقعی تولید نمی‌کند.
- شکاف باز ADR-0046 decision 17: اندازه‌گیری loss/jitter روی مسیر واقعی بین دو endpoint، نه تزریق مصنوعی در endpoint.
- ثبت روش، تعداد نمونه، جهت، اندازه payload/MTU، مفروضات ساعت، محیط و محدودیت‌ها.
- NAT rebinding، PMTU، per-tuple performance و Reverse UDP تا زمان تست مستقل UNKNOWN/NOT VERIFIED باقی بمانند.
- Reverse UDP فقط پس از ADR پذیرفته‌شده و بررسی امنیتی مستقل قابل شروع است.

معیار تکمیل: harness قابل تکرار و گزارش واقعی مسیر؛ اعداد شبیه‌سازی‌شده به‌عنوان path evidence ثبت نشوند.

## اولویت ۴ — مستندات، مجوز و Fleet

- همگام‌سازی README، quickstart فارسی، ARCHITECTURE، Roadmap، Release docs و همین برنامه با کد و نسخه واقعی.
- تفکیک دقیق Stable، Preview و Experimental.
- تعیین تکلیف ناسازگاری metadata مجوز بین ریشه پروژه (proprietary/All Rights Reserved) و `panel-react` (AGPL-3.0-only) پیش از توزیع.
- پس از اولویت‌های Core و React، PR #445 را با main زنده همگام و مسیر expired-offer / queue-restart recovery را رفع کن؛ سپس پذیرش اختصاصی Fleet دو‌سروری اجرا شود. وضعیت mergeability آن باید روی head و base زنده دوباره خوانده شود؛ گزارش تعارض قدیمی روی `e3083b6` به‌تنهایی وضعیت فعلی را اثبات نمی‌کند.
- PR #498 با merge commit `139e3649` ادغام شده و قابلیت آن همچنان دستی است؛ این برنامه مجوز dispatch یا استفاده روی میزبان واقعی را صادر نمی‌کند.

## اولویت ۵ — ممیزی مستقل و آمادگی امنیتی

- بررسی مستقل امنیت datagram plane
- بررسی TLS 1.3، mTLS، PKI، CRL، fingerprint، Agent token، Root helper و systemd hardening
- ثبت یافته‌ها، شدت، اصلاحات و شواهد
- دریافت امضای reviewer مستقل و تأیید انسانی S5

معیار تکمیل: reviewer واقعی و مستقل، گزارش امضاشده و بسته‌شدن یافته‌های لازم. عامل اجراکننده حق self-approve یا اعلام Production readiness ندارد.

## ترتیب اجرایی مأموریت M06

M0 بررسی وضعیت زنده و CRL → M1 مسیر اصلی → M2 پنل React → M3 اندازه‌گیری واقعی → M4 مستندات و سپس Fleet → M5 ممیزی مستقل و S5.

## قواعد اجرایی

- پیش از هر اقدام، SHA زنده main، وضعیت PRها، workflowها و Issue #2 را بررسی کن.
- branch/worktree مستقل بساز؛ تغییرات کاربر، branchها و workflowهای فعال را حفظ کن.
- هر کار را کوچک و قابل بازبینی نگه دار؛ تست هدفمند و سپس CI مرتبط را اجرا کن.
- CI، local test، simulation، LAB، independent review و production evidence را با هم یکی نکن.
- هیچ قابلیت Preview/Experimental بدون شواهد Stable معرفی نشود.
- هیچ عملیات واقعی میزبان، renew/push CRL، SSH یا dispatch بدون مجوز task-specific انجام نشود.
- Merge، release، signing و deploy دروازه‌های جدا هستند و به مجوز مستقل نیاز دارند.
- Go وارد هسته Rust نشود؛ CAP_NET_ADMIN، تغییر خودکار firewall و داده ساختگی ممنوع است.
- در هر checkpoint، task انتخاب‌شده، SHA، فایل‌های تغییرکرده، تست‌ها، blockerها و اقدام بعدی را در Issue #2 و [Mission #543](https://github.com/zarkmakerburg/BAFT-TUNNEL/issues/543) ثبت کن.
- پس از اتمام هر بخش، به امن‌ترین کار بعدی برو؛ فقط گزارش وضعیت نده.

## تعریف پایان مأموریت

- مسیر اصلی و گردش‌کار اپراتوری React معیارهای پذیرش خود را پاس کرده باشند.
- ادعاهای Dataplane بر اندازه‌گیری واقعی مسیر متکی باشند. یک gate مسدودشده (M3) می‌تواند با blocker مستند و قابل‌دیدن برای مالک **به تعویق** بیفتد، اما هرگز «کامل» ثبت نمی‌شود: تا آن زمان هیچ ادعای path/loss/jitter/per-tuple مجاز نیست، `v0.6.0` بدون گذر از M3 منتشر نمی‌شود و مأموریت برای همان gate باز می‌ماند. همین قاعده در `docs/PRODUCT_ROADMAP.md` §9.13 تکرار شده است.
- مستندات و metadata مجوز همگرا شده یا تصمیم مالک ثبت شده باشد.
- Fleet با شواهد مستقل پذیرفته یا با blocker روشن تعویق شده باشد.
- ممیزی مستقل و S5 انسانی مستند باشند.
- هیچ انتشار یا ادعای Production readiness بدون عبور از دروازه‌های مربوط انجام نشود.
