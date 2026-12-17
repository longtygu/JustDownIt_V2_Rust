#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Language {
    System,
    Vi,
    En,
    Ru,
    Ja,
    Ko,
    Th,
    De,
}

impl Language {
    pub const ALL: &[Language] = &[
        Language::System,
        Language::Vi,
        Language::En,
        Language::Ru,
        Language::Ja,
        Language::Ko,
        Language::Th,
        Language::De,
    ];

    pub fn code(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Vi => "vi",
            Self::En => "en",
            Self::Ru => "ru",
            Self::Ja => "ja",
            Self::Ko => "ko",
            Self::Th => "th",
            Self::De => "de",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::System => "System Default (Auto)",
            Self::Vi => "Tiếng Việt (Vietnamese)",
            Self::En => "English",
            Self::Ru => "Русский (Russian)",
            Self::Ja => "日本語 (Japanese)",
            Self::Ko => "한국어 (Korean)",
            Self::Th => "ไทย (Thai)",
            Self::De => "Deutsch (German)",
        }
    }

    pub fn from_code(raw: &str) -> Self {
        let lower = raw.trim().to_ascii_lowercase();
        let prefix = lower.split(['-', '_']).next().unwrap_or("system");
        match prefix {
            "vi" => Self::Vi,
            "en" => Self::En,
            "ru" => Self::Ru,
            "ja" => Self::Ja,
            "ko" => Self::Ko,
            "th" => Self::Th,
            "de" => Self::De,
            _ => Self::System,
        }
    }

    /// Resolves `Language::System` against `LANG`/`LC_ALL` environment hints, defaulting to `En`.
    pub fn resolve_effective(self) -> Self {
        if self != Self::System {
            return self;
        }
        for var in ["LC_ALL", "LANG", "LC_MESSAGES"] {
            if let Ok(val) = std::env::var(var) {
                let parsed = Self::from_code(&val);
                if parsed != Self::System {
                    return parsed;
                }
            }
        }
        Self::En
    }
}

impl std::fmt::Display for Language {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.display_name())
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Localization {
    selected: Language,
    effective: Language,
}

impl Default for Localization {
    fn default() -> Self {
        Self::new("system")
    }
}

impl Localization {
    pub fn new(code: &str) -> Self {
        let selected = Language::from_code(code);
        Self {
            selected,
            effective: selected.resolve_effective(),
        }
    }

    pub fn selected(&self) -> Language {
        self.selected
    }

    pub fn effective(&self) -> Language {
        self.effective
    }

    pub fn set_language(&mut self, lang: Language) {
        self.selected = lang;
        self.effective = lang.resolve_effective();
    }

    pub fn tr(&self, key: &'static str) -> &'static str {
        lookup(self.effective, key)
            .or_else(|| lookup(Language::En, key))
            .unwrap_or(key)
    }
}

fn lookup(lang: Language, key: &str) -> Option<&'static str> {
    match lang {
        Language::Vi => lookup_vi(key),
        Language::En => lookup_en(key),
        Language::Ru => lookup_ru(key),
        Language::Ja => lookup_ja(key),
        Language::Ko => lookup_ko(key),
        Language::Th => lookup_th(key),
        Language::De => lookup_de(key),
        Language::System => lookup_en(key),
    }
}

fn lookup_en(key: &str) -> Option<&'static str> {
    Some(match key {
        "App_Title" => "JustDownIt V2 — High-Speed Multi-Platform Download Manager",
        "Nav_AddUrl" => "Add URL",
        "Nav_Batch" => "Batch",
        "Nav_Start" => "Start",
        "Nav_Pause" => "Pause",
        "Nav_StopAll" => "Stop All",
        "Nav_Convert" => "Convert",
        "Nav_Queues" => "Queues",
        "Nav_Rules" => "Rules",
        "Nav_Settings" => "Settings",
        "Nav_RemoteZip" => "Remote ZIP",
        "Nav_Donate" => "Support",
        "Main_SearchPlaceholder" => "Search filename, URL, category...",
        "Sidebar_Status" => "STATUS",
        "Sidebar_Categories" => "CATEGORIES",
        "Sidebar_Media" => "MEDIA (YT-DLP)",
        "Sidebar_Torrent" => "TORRENT",
        "Sidebar_Queues" => "QUEUES",
        "Filter_All" => "All Downloads",
        "Filter_Active" => "Downloading",
        "Filter_Paused" => "Paused",
        "Filter_Completed" => "Completed",
        "Filter_Failed" => "Failed",
        "Filter_AllCategories" => "All Categories",
        "Filter_Video" => "Video",
        "Filter_Audio" => "Audio",
        "Filter_Documents" => "Documents",
        "Filter_Archives" => "Archives",
        "Filter_Programs" => "Programs",
        "Filter_General" => "General",
        "Filter_MediaAll" => "All Media",
        "Filter_TorrentAll" => "All Torrents",
        "Filter_Seeding" => "Seeding",
        "Mode_Single" => "Single",
        "Mode_Bulk" => "Bulk Select",
        "Bulk_SelectAll" => "Select All",
        "Bulk_Clear" => "Clear",
        "Bulk_Start" => "Start Selected",
        "Bulk_Pause" => "Pause Selected",
        "Bulk_Remove" => "Remove",
        "Bulk_DeleteFiles" => "Delete + Files",
        "Col_Type" => "Type",
        "Col_Filename" => "Filename",
        "Col_Size" => "Size",
        "Col_Progress" => "Progress",
        "Col_Speed" => "Speed",
        "Col_Eta" => "ETA",
        "Col_Connections" => "Conn",
        "Col_Status" => "Status",
        "Col_Actions" => "Actions",
        "Empty_Title" => "Ready for High-Speed Downloads",
        "Empty_Subtitle" => "Paste a URL, drop a .torrent / magnet link, or capture downloads automatically from your browser extension.",
        "Inspector_Title" => "Live Inspector",
        "Inspector_TabOverview" => "Overview & Speed",
        "Inspector_TabSegments" => "Dynamic Segments",
        "Inspector_TabLogs" => "Connection Logs",
        "Inspector_SpeedGraph" => "Live Throughput",
        "Inspector_SelectFileHint" => "Select a download to inspect live file details, segments, and connection logs.",
        "Inspector_CompactView" => "Compact Bar",
        "Inspector_DetailedView" => "Detailed Cards",
        "Status_TotalSpeed" => "Total Speed:",
        "Status_TasksLabel" => "Tasks:",
        "Perf_Eco" => "Eco",
        "Perf_Balance" => "Balance",
        "Perf_Turbo" => "Turbo",
        "Perf_Heavy" => "24/7",
        "Perf_Auto" => "Auto",
        "Settings_Title" => "Settings — JustDownIt V2",
        "Settings_Tab_General" => "General",
        "Settings_Tab_Appearance" => "Appearance & Themes",
        "Settings_Tab_Downloads" => "Downloads & Engine",
        "Settings_Tab_PostProcessing" => "Post-Processing",
        "Settings_Tab_Integrations" => "Browser, Web UI & API",
        "Settings_Tab_Updates" => "Updates & Tools",
        "Settings_Tab_Diagnostics" => "Diagnostics",
        "Settings_Tab_About" => "About",
        "Settings_Save" => "Save & Apply",
        "Settings_Cancel" => "Close",
        "Settings_Reset" => "Reset Defaults",
        "Settings_Renderer_Title" => "Graphics Renderer Backend",
        "Settings_Renderer_Gpu" => "Enable GPU Hardware Acceleration (wgpu — requires restart; default is CPU tiny-skia for maximum stability)",
        "Common_Cancel" => "Cancel",
        "Common_Close" => "Close",
        "Common_Browse" => "Browse...",
        "Common_Refresh" => "Refresh",
        "Common_Delete" => "Delete",
        "Common_Add" => "Add",
        "Common_DownloadNow" => "Download Now",
        "Common_AddPaused" => "Add Paused",
        "Dialog_Add_Title" => "Add New Download",
        "Dialog_Batch_Title" => "Batch Wildcard Download",
        "Dialog_Media_Title" => "Media Downloader (yt-dlp)",
        "Dialog_Converter_Title" => "Media Converter (FFmpeg)",
        "Dialog_Torrent_Title" => "Add Torrent / Magnet",
        "Dialog_BrowserPopup_Title" => "Browser Download Captured",
        "Dialog_RemoteZip_Title" => "Remote ZIP Explorer",
        "Dialog_RefreshAddr_Title" => "Refresh Expired Download URL",
        "Dialog_TaskDetails_Title" => "Task Details & Live Preview",
        "Dialog_Queues_Title" => "Queue & Schedule Manager",
        "Dialog_Rules_Title" => "Category Rules & Simulator",
        "Dialog_Donate_Title" => "Support JustDownIt V2",
        "Dialog_Power_Title" => "Post-Download Power Action",
        "Widget_Mini_Title" => "JustDownIt Mini",
        "Widget_DropZone_Title" => "Drop Zone",
        _ => return None,
    })
}

fn lookup_vi(key: &str) -> Option<&'static str> {
    Some(match key {
        "App_Title" => "JustDownIt V2 — Trình Tăng Tốc Tải Xuống Đa Nền Tảng",
        "Nav_AddUrl" => "Thêm URL",
        "Nav_Batch" => "Tải hàng loạt",
        "Nav_Start" => "Bắt đầu",
        "Nav_Pause" => "Tạm dừng",
        "Nav_StopAll" => "Dừng tất cả",
        "Nav_Convert" => "Chuyển đổi",
        "Nav_Queues" => "Hàng đợi",
        "Nav_Rules" => "Phân loại",
        "Nav_Settings" => "Cài đặt",
        "Nav_RemoteZip" => "ZIP từ xa",
        "Nav_Donate" => "Ủng hộ",
        "Main_SearchPlaceholder" => "Tìm tên tệp, đường dẫn, danh mục...",
        "Sidebar_Status" => "TRẠNG THÁI",
        "Sidebar_Categories" => "DANH MỤC",
        "Sidebar_Media" => "MEDIA (YT-DLP)",
        "Sidebar_Torrent" => "TORRENT",
        "Sidebar_Queues" => "HÀNG ĐỢI",
        "Filter_All" => "Tất cả tải xuống",
        "Filter_Active" => "Đang tải",
        "Filter_Paused" => "Tạm dừng",
        "Filter_Completed" => "Hoàn tất",
        "Filter_Failed" => "Lỗi",
        "Filter_AllCategories" => "Tất cả danh mục",
        "Filter_Video" => "Video",
        "Filter_Audio" => "Âm thanh",
        "Filter_Documents" => "Tài liệu",
        "Filter_Archives" => "Tệp nén",
        "Filter_Programs" => "Phần mềm",
        "Filter_General" => "Khác",
        "Filter_MediaAll" => "Tất cả Media",
        "Filter_TorrentAll" => "Tất cả Torrent",
        "Filter_Seeding" => "Đang Seed",
        "Mode_Single" => "Chọn đơn",
        "Mode_Bulk" => "Chọn nhiều",
        "Bulk_SelectAll" => "Chọn tất cả",
        "Bulk_Clear" => "Bỏ chọn",
        "Bulk_Start" => "Tải đã chọn",
        "Bulk_Pause" => "Tạm dừng chọn",
        "Bulk_Remove" => "Xóa khỏi DS",
        "Bulk_DeleteFiles" => "Xóa kèm tệp",
        "Col_Type" => "Loại",
        "Col_Filename" => "Tên tệp",
        "Col_Size" => "Kích thước",
        "Col_Progress" => "Tiến độ",
        "Col_Speed" => "Tốc độ",
        "Col_Eta" => "Còn lại",
        "Col_Connections" => "Luồng",
        "Col_Status" => "Trạng thái",
        "Col_Actions" => "Thao tác",
        "Empty_Title" => "Sẵn sàng tải xuống tốc độ cao",
        "Empty_Subtitle" => "Dán URL, thả liên kết .torrent / magnet, hoặc để tiện ích trình duyệt tự động bắt link tải.",
        "Inspector_Title" => "Trình theo dõi trực tiếp",
        "Inspector_TabOverview" => "Tổng quan & Tốc độ",
        "Inspector_TabSegments" => "Phân đoạn động",
        "Inspector_TabLogs" => "Nhật ký kết nối",
        "Inspector_SpeedGraph" => "Biểu đồ tốc độ",
        "Inspector_SelectFileHint" => "Chọn một tác vụ để xem chi tiết tệp, phân đoạn động và nhật ký kết nối.",
        "Inspector_CompactView" => "Thanh gộp gọn",
        "Inspector_DetailedView" => "Thẻ chi tiết",
        "Status_TotalSpeed" => "Tổng tốc độ:",
        "Status_TasksLabel" => "Tác vụ:",
        "Perf_Eco" => "Tiết kiệm",
        "Perf_Balance" => "Cân bằng",
        "Perf_Turbo" => "Tăng tốc",
        "Perf_Heavy" => "Tải 24/7",
        "Perf_Auto" => "Tự động",
        "Settings_Title" => "Cài đặt — JustDownIt V2",
        "Settings_Tab_General" => "Chung",
        "Settings_Tab_Appearance" => "Giao diện & Chủ đề",
        "Settings_Tab_Downloads" => "Tải xuống & Engine",
        "Settings_Tab_PostProcessing" => "Hậu xử lý",
        "Settings_Tab_Integrations" => "Trình duyệt & Web UI",
        "Settings_Tab_Updates" => "Cập nhật & Công cụ",
        "Settings_Tab_Diagnostics" => "Chẩn đoán",
        "Settings_Tab_About" => "Giới thiệu",
        "Settings_Save" => "Lưu & Áp dụng",
        "Settings_Cancel" => "Đóng",
        "Settings_Reset" => "Khôi phục mặc định",
        "Settings_Renderer_Title" => "Bộ dựng đồ họa (Renderer)",
        "Settings_Renderer_Gpu" => "Bật tăng tốc GPU (wgpu — cần khởi động lại; mặc định là CPU tiny-skia ổn định đa nền tảng)",
        "Common_Cancel" => "Hủy",
        "Common_Close" => "Đóng",
        "Common_Browse" => "Chọn...",
        "Common_Refresh" => "Làm mới",
        "Common_Delete" => "Xóa",
        "Common_Add" => "Thêm",
        "Common_DownloadNow" => "Tải ngay",
        "Common_AddPaused" => "Thêm (Tạm dừng)",
        "Dialog_Add_Title" => "Thêm liên kết tải mới",
        "Dialog_Batch_Title" => "Tải hàng loạt theo mẫu Wildcard",
        "Dialog_Media_Title" => "Tải Video / Âm thanh (yt-dlp)",
        "Dialog_Converter_Title" => "Chuyển đổi Media (FFmpeg)",
        "Dialog_Torrent_Title" => "Thêm Torrent / Magnet",
        "Dialog_BrowserPopup_Title" => "Bắt được liên kết từ trình duyệt",
        "Dialog_RemoteZip_Title" => "Duyệt & Tải lẻ trong ZIP từ xa",
        "Dialog_RefreshAddr_Title" => "Cập nhật lại đường dẫn đã hết hạn",
        "Dialog_TaskDetails_Title" => "Chi tiết tác vụ & Xem trước",
        "Dialog_Queues_Title" => "Quản lý Hàng đợi & Lịch tải",
        "Dialog_Rules_Title" => "Quy tắc phân loại & Trình thử nghiệm",
        "Dialog_Donate_Title" => "Ủng hộ dự án JustDownIt V2",
        "Dialog_Power_Title" => "Hành động nguồn sau khi tải xong",
        "Widget_Mini_Title" => "Tiện ích nổi",
        "Widget_DropZone_Title" => "Vùng thả liên kết",
        _ => return None,
    })
}

fn lookup_ru(key: &str) -> Option<&'static str> {
    Some(match key {
        "Nav_AddUrl" => "Добавить URL",
        "Nav_Batch" => "Пакет",
        "Nav_Start" => "Старт",
        "Nav_Pause" => "Пауза",
        "Nav_StopAll" => "Стоп все",
        "Nav_Convert" => "Конвертер",
        "Nav_Queues" => "Очереди",
        "Nav_Rules" => "Правила",
        "Nav_Settings" => "Настройки",
        "Main_SearchPlaceholder" => "Поиск по имени, URL, категории...",
        "Filter_All" => "Все загрузки",
        "Filter_Active" => "Загружается",
        "Filter_Paused" => "Пауза",
        "Filter_Completed" => "Завершено",
        "Filter_Failed" => "Ошибка",
        "Settings_Title" => "Настройки — JustDownIt V2",
        "Settings_Save" => "Сохранить",
        "Status_TotalSpeed" => "Скорость:",
        "Status_TasksLabel" => "Задачи:",
        _ => return None,
    })
}

fn lookup_ja(key: &str) -> Option<&'static str> {
    Some(match key {
        "Nav_AddUrl" => "URLを追加",
        "Nav_Batch" => "一括追加",
        "Nav_Start" => "開始",
        "Nav_Pause" => "一時停止",
        "Nav_StopAll" => "すべて停止",
        "Nav_Convert" => "変換",
        "Nav_Queues" => "キュー",
        "Nav_Rules" => "ルール",
        "Nav_Settings" => "設定",
        "Main_SearchPlaceholder" => "ファイル名・URL・カテゴリを検索...",
        "Filter_All" => "すべてのダウンロード",
        "Filter_Active" => "ダウンロード中",
        "Filter_Paused" => "一時停止",
        "Filter_Completed" => "完了",
        "Filter_Failed" => "失敗",
        "Settings_Title" => "設定 — JustDownIt V2",
        "Settings_Save" => "保存して適用",
        "Status_TotalSpeed" => "合計速度:",
        "Status_TasksLabel" => "タスク:",
        _ => return None,
    })
}

fn lookup_ko(key: &str) -> Option<&'static str> {
    Some(match key {
        "Nav_AddUrl" => "URL 추가",
        "Nav_Batch" => "일괄 추가",
        "Nav_Start" => "시작",
        "Nav_Pause" => "일시정지",
        "Nav_StopAll" => "모두 중지",
        "Nav_Convert" => "변환",
        "Nav_Queues" => "대기열",
        "Nav_Rules" => "규칙",
        "Nav_Settings" => "설정",
        "Main_SearchPlaceholder" => "파일명, URL, 카테고리 검색...",
        "Filter_All" => "전체 다운로드",
        "Filter_Active" => "다운로드 중",
        "Filter_Paused" => "일시정지",
        "Filter_Completed" => "완료",
        "Filter_Failed" => "실패",
        "Settings_Title" => "설정 — JustDownIt V2",
        "Settings_Save" => "저장 및 적용",
        "Status_TotalSpeed" => "총 속도:",
        "Status_TasksLabel" => "작업:",
        _ => return None,
    })
}

fn lookup_th(key: &str) -> Option<&'static str> {
    Some(match key {
        "Nav_AddUrl" => "เพิ่ม URL",
        "Nav_Batch" => "ดาวน์โหลดกลุ่ม",
        "Nav_Start" => "เริ่ม",
        "Nav_Pause" => "หยุดชั่วคราว",
        "Nav_StopAll" => "หยุดทั้งหมด",
        "Nav_Convert" => "แปลงไฟล์",
        "Nav_Queues" => "คิว",
        "Nav_Rules" => "กฎหมวดหมู่",
        "Nav_Settings" => "ตั้งค่า",
        "Main_SearchPlaceholder" => "ค้นหาชื่อไฟล์, URL, หมวดหมู่...",
        "Filter_All" => "ดาวน์โหลดทั้งหมด",
        "Filter_Active" => "กำลังดาวน์โหลด",
        "Filter_Paused" => "หยุดชั่วคราว",
        "Filter_Completed" => "เสร็จสิ้น",
        "Filter_Failed" => "ล้มเหลว",
        "Settings_Title" => "การตั้งค่า — JustDownIt V2",
        "Settings_Save" => "บันทึกและใช้งาน",
        "Status_TotalSpeed" => "ความเร็วรวม:",
        "Status_TasksLabel" => "งาน:",
        _ => return None,
    })
}

fn lookup_de(key: &str) -> Option<&'static str> {
    Some(match key {
        "Nav_AddUrl" => "URL hinzufügen",
        "Nav_Batch" => "Stapel",
        "Nav_Start" => "Starten",
        "Nav_Pause" => "Pause",
        "Nav_StopAll" => "Alle stoppen",
        "Nav_Convert" => "Konvertieren",
        "Nav_Queues" => "Warteschlangen",
        "Nav_Rules" => "Regeln",
        "Nav_Settings" => "Einstellungen",
        "Main_SearchPlaceholder" => "Dateiname, URL oder Kategorie suchen...",
        "Filter_All" => "Alle Downloads",
        "Filter_Active" => "Aktiv",
        "Filter_Paused" => "Pausiert",
        "Filter_Completed" => "Abgeschlossen",
        "Filter_Failed" => "Fehlgeschlagen",
        "Settings_Title" => "Einstellungen — JustDownIt V2",
        "Settings_Save" => "Speichern",
        "Status_TotalSpeed" => "Gesamtgeschwindigkeit:",
        "Status_TasksLabel" => "Aufgaben:",
        _ => return None,
    })
}
