//! 해석 결과의 꼴. 직렬화한 JSON의 키 차례와 값이 파이썬 참조 결과와 바이트까지 같다.

use serde::ser::{SerializeMap, SerializeSeq};
use serde::{Serialize, Serializer};
use std::fmt;
use std::ops::{Index, IndexMut};

/// 해석 결과 형식 이름.
pub const VERSION: &str = "parts-estimate-sheet-1";
/// 받는 읽기 보고 형식 이름.
pub const READ_FORMAT: &str = "parts-xlsx-read-1";
/// 머리글을 자동으로 찾는 마지막 행.
pub const MAX_HEADER_ROW: u32 = 50;
/// 줄에 싣는 제목 경로의 최대 길이.
pub const MAX_PATH: usize = 8;
/// 장부 줄 수 상한.
pub const MAX_LINES: usize = 20_000;
/// 해석 상태(`STATUSES`).
pub const STATUSES: [&str; 2] = ["PARSED", "NEEDS_MAPPING"];
/// 줄 표시가 아닌 찾은 점 종류. 찾은 점 종류 전체(`FINDING_KINDS`)는 이 다섯 뒤에 `FLAGS`가 이어진다.
pub const FINDING_KINDS_BEFORE_FLAGS: [&str; 5] = [
    "AMBIGUOUS_ROLE",
    "HIDDEN_COLUMN",
    "MISSING_COMPONENT_PRICES",
    "HEADER_REPEAT",
    "UNCLEAR_ROW",
];
/// 워크시트 행 수 상한.
pub(crate) const MAX_ROW: u32 = 1_048_576;
/// 워크시트 열 수 상한.
pub(crate) const MAX_COLUMN: u32 = 16_384;

/// 오류 종류.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorCode {
    /// 보고·칸·구간·인자·장부 변환 입력의 형상이 계약에 맞지 않는다.
    Invalid,
    /// 이름이 같은 시트가 없거나 워크시트가 아니다.
    NotFound,
    /// 정확한 셈의 정밀도 또는 장부 줄 수 상한을 넘었다.
    Limit,
}

impl ErrorCode {
    /// 모든 오류 종류(`ERROR_CODES` 차례).
    pub const ALL: [ErrorCode; 3] = [ErrorCode::Invalid, ErrorCode::NotFound, ErrorCode::Limit];

    /// 파이썬 `SheetError.code` 글.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorCode::Invalid => "INVALID",
            ErrorCode::NotFound => "NOT_FOUND",
            ErrorCode::Limit => "LIMIT",
        }
    }
}

/// 해석기 오류. 파이썬 `SheetError(code, message)`에 해당하며 `Display`는 `CODE: 설명`이다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SheetError {
    /// 오류 종류.
    pub code: ErrorCode,
    /// 설명(영어 고정 글).
    pub message: &'static str,
}

impl SheetError {
    pub(crate) fn invalid(message: &'static str) -> Self {
        Self {
            code: ErrorCode::Invalid,
            message,
        }
    }

    pub(crate) fn not_found(message: &'static str) -> Self {
        Self {
            code: ErrorCode::NotFound,
            message,
        }
    }

    pub(crate) fn limit(message: &'static str) -> Self {
        Self {
            code: ErrorCode::Limit,
            message,
        }
    }

    /// 정확한 셈이 정밀도를 넘었을 때의 오류(파이썬이 `DecimalException`을 바꿔 던지는 것).
    pub(crate) fn precision() -> Self {
        Self::limit("exact calculation exceeds supported precision")
    }
}

impl fmt::Display for SheetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code.as_str(), self.message)
    }
}

impl std::error::Error for SheetError {}

/// 계약 위반이면 `INVALID`로 끝낸다. 파이썬 `_require`.
pub(crate) fn require(condition: bool, message: &'static str) -> Result<(), SheetError> {
    if condition {
        Ok(())
    } else {
        Err(SheetError::invalid(message))
    }
}

macro_rules! named_enum {
    ($(#[$meta:meta])* $name:ident, $all:ident, $count:expr, { $($variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum $name { $(#[doc = $text] $variant),+ }

        impl $name {
            /// 계약에 정한 차례대로 모든 값.
            pub const $all: [$name; $count] = [$($name::$variant),+];

            /// 계약의 이름 글.
            #[must_use]
            pub fn as_str(self) -> &'static str {
                match self { $($name::$variant => $text),+ }
            }

            /// 이름 글에서 찾는다.
            #[must_use]
            pub fn from_name(text: &str) -> Option<Self> {
                match text { $($text => Some($name::$variant),)+ _ => None }
            }

            /// 차례 번호(0부터).
            #[must_use]
            pub fn index(self) -> usize {
                self as usize
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(self.as_str())
            }
        }
    };
}

named_enum!(
    /// 열 역할. 차례는 공개 상수 `ROLES`와 같다.
    Role, ALL, 15, {
        Number => "NUMBER", Code => "CODE", Name => "NAME", Spec => "SPEC", Unit => "UNIT",
        Quantity => "QUANTITY", MaterialPrice => "MATERIAL_PRICE", MaterialAmount => "MATERIAL_AMOUNT",
        LaborPrice => "LABOR_PRICE", LaborAmount => "LABOR_AMOUNT", ExpensePrice => "EXPENSE_PRICE",
        ExpenseAmount => "EXPENSE_AMOUNT", TotalPrice => "TOTAL_PRICE", TotalAmount => "TOTAL_AMOUNT",
        Note => "NOTE",
    }
);

impl Role {
    /// 글 역할(`TEXT_ROLES`).
    pub const TEXT: [Role; 6] = [
        Role::Number,
        Role::Code,
        Role::Name,
        Role::Spec,
        Role::Unit,
        Role::Note,
    ];
    /// 숫자 역할(`NUMBER_ROLES`).
    pub const NUMBERS: [Role; 9] = [
        Role::Quantity,
        Role::MaterialPrice,
        Role::MaterialAmount,
        Role::LaborPrice,
        Role::LaborAmount,
        Role::ExpensePrice,
        Role::ExpenseAmount,
        Role::TotalPrice,
        Role::TotalAmount,
    ];
    /// 금액 역할(`AMOUNT_ROLES`): 재료·노무·경비·합계.
    pub const AMOUNTS: [Role; 4] = [
        Role::MaterialAmount,
        Role::LaborAmount,
        Role::ExpenseAmount,
        Role::TotalAmount,
    ];
    /// 꼭 있어야 하는 역할(`REQUIRED_ROLES`).
    pub const REQUIRED: [Role; 3] = [Role::Name, Role::Unit, Role::Quantity];

    /// 글 역할인가.
    #[must_use]
    pub fn is_text(self) -> bool {
        Self::TEXT.contains(&self)
    }

    /// 줄바꿈을 그대로 두는 글 역할인가(`MULTILINE_ROLES`).
    #[must_use]
    pub fn is_multiline(self) -> bool {
        matches!(self, Role::Name | Role::Spec | Role::Note)
    }

    /// 글 역할의 길이 상한(`TEXT_LIMITS`). 숫자 역할은 `None`.
    #[must_use]
    pub fn text_limit(self) -> Option<usize> {
        match self {
            Role::Number | Role::Code | Role::Name | Role::Spec => Some(200),
            Role::Unit => Some(20),
            Role::Note => Some(1000),
            _ => None,
        }
    }
}

/// 역할마다 값 하나를 갖는 표. 직렬화하면 `ROLES` 차례의 맵이다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoleMap<T>(pub [T; 15]);

impl<T: Default> Default for RoleMap<T> {
    fn default() -> Self {
        Self(std::array::from_fn(|_| T::default()))
    }
}

impl<T> Index<Role> for RoleMap<T> {
    type Output = T;
    fn index(&self, role: Role) -> &T {
        &self.0[role.index()]
    }
}

impl<T> IndexMut<Role> for RoleMap<T> {
    fn index_mut(&mut self, role: Role) -> &mut T {
        &mut self.0[role.index()]
    }
}

impl<T: Serialize> Serialize for RoleMap<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(Role::ALL.len()))?;
        for role in Role::ALL {
            map.serialize_entry(role.as_str(), &self[role])?;
        }
        map.end()
    }
}

named_enum!(
    /// 줄 종류.
    RowKind, ALL, 7, {
        Heading => "HEADING", Item => "ITEM", Subtotal => "SUBTOTAL", Total => "TOTAL", Note => "NOTE",
        HeaderRepeat => "HEADER_REPEAT", Unclear => "UNCLEAR",
    }
);

named_enum!(
    /// 금액 근거.
    PriceBasis, ALL, 3, {
        ProvisionalSum => "PROVISIONAL_SUM", LumpSum => "LUMP_SUM", Unknown => "UNKNOWN",
    }
);

named_enum!(
    /// 줄 표시. 차례는 공개 상수 `FLAGS`와 같다.
    Flag, ALL, 21, {
        Hidden => "HIDDEN", Merged => "MERGED", NumberText => "NUMBER_TEXT", FloatRounded => "FLOAT_ROUNDED",
        BadNumber => "BAD_NUMBER", ErrorCell => "ERROR_CELL", NoCache => "NO_CACHE", OutOfRange => "OUT_OF_RANGE",
        NegativeQuantity => "NEGATIVE_QUANTITY", NameInherited => "NAME_INHERITED", TextCleaned => "TEXT_CLEANED",
        TextTruncated => "TEXT_TRUNCATED", BadCode => "BAD_CODE", DeepPath => "DEEP_PATH",
        DuplicateLine => "DUPLICATE_LINE", SumMismatch => "SUM_MISMATCH", RoundingOutlier => "ROUNDING_OUTLIER",
        OwnerSupply => "OWNER_SUPPLY", PricedElsewhere => "PRICED_ELSEWHERE", BlankAsZero => "BLANK_AS_ZERO",
        RatioUnlinked => "RATIO_UNLINKED",
    }
);

/// 표시 모음. 직렬화하면 `FLAGS` 차례의 목록이다.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FlagSet(u32);

impl FlagSet {
    /// 나쁜 숫자 칸 표시 넷(`_BAD_MARKS`).
    pub(crate) const BAD_MARKS: FlagSet = FlagSet(
        1 << Flag::BadNumber as u32
            | 1 << Flag::ErrorCell as u32
            | 1 << Flag::NoCache as u32
            | 1 << Flag::OutOfRange as u32,
    );

    /// 표시 하나만 든 모음.
    #[must_use]
    pub fn only(flag: Flag) -> Self {
        FlagSet(1 << flag as u32)
    }

    /// 표시를 더한다.
    pub fn insert(&mut self, flag: Flag) {
        self.0 |= 1 << flag as u32;
    }

    /// 표시를 뺀다.
    pub fn remove(&mut self, flag: Flag) {
        self.0 &= !(1 << flag as u32);
    }

    /// 다른 모음의 표시를 모두 더한다.
    pub fn extend(&mut self, other: FlagSet) {
        self.0 |= other.0;
    }

    /// 표시가 들어 있는가.
    #[must_use]
    pub fn contains(self, flag: Flag) -> bool {
        self.0 & (1 << flag as u32) != 0
    }

    /// 다른 모음과 겹치는 표시가 있는가.
    #[must_use]
    pub fn intersects(self, other: FlagSet) -> bool {
        self.0 & other.0 != 0
    }

    /// 비었는가.
    #[must_use]
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// `FLAGS` 차례로 든 표시.
    pub fn iter(self) -> impl Iterator<Item = Flag> {
        Flag::ALL
            .into_iter()
            .filter(move |flag| self.contains(*flag))
    }
}

impl Serialize for FlagSet {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(None)?;
        for flag in self.iter() {
            seq.serialize_element(flag.as_str())?;
        }
        seq.end()
    }
}

named_enum!(
    /// 금액의 몫. 비율 줄의 `component`는 앞의 셋, `base_component`는 넷 모두 쓴다.
    Component, ALL, 4, {
        Material => "material", Labor => "labor", Expense => "expense", Total => "total",
    }
);

impl Component {
    /// 재료·노무·경비.
    pub const PARTS: [Component; 3] = [Component::Material, Component::Labor, Component::Expense];

    /// 이 몫의 단가 역할.
    #[must_use]
    pub fn price_role(self) -> Role {
        match self {
            Component::Material => Role::MaterialPrice,
            Component::Labor => Role::LaborPrice,
            Component::Expense => Role::ExpensePrice,
            Component::Total => Role::TotalPrice,
        }
    }

    /// 이 몫의 금액 역할.
    #[must_use]
    pub fn amount_role(self) -> Role {
        match self {
            Component::Material => Role::MaterialAmount,
            Component::Labor => Role::LaborAmount,
            Component::Expense => Role::ExpenseAmount,
            Component::Total => Role::TotalAmount,
        }
    }
}

/// 비율 줄 연결(`ratio`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Ratio {
    /// 비율로 셈하는 몫.
    pub component: Component,
    /// 기준 금액의 몫.
    pub base_component: Component,
    /// 율(정규 10진 글).
    pub rate: String,
    /// 기준 행 번호(오름차순).
    pub base_rows: Vec<u32>,
}

/// 해석한 줄 하나.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Row {
    /// 워크시트 행 번호.
    pub row: u32,
    /// 줄 종류.
    pub kind: RowKind,
    /// 제목 줄의 층.
    pub level: Option<u32>,
    /// 제목 줄의 번호 뺀 제목.
    pub title: Option<String>,
    /// 이 줄을 감싸는 제목들(앞 8개).
    pub path: Vec<String>,
    /// 역할별 값. 숫자는 정규 10진 글.
    pub values: RoleMap<Option<String>>,
    /// ITEM 줄의 금액 근거.
    pub price_basis: Option<PriceBasis>,
    /// ITEM 줄의 줄 키.
    pub line_key: Option<String>,
    /// 표시.
    pub flags: FlagSet,
    /// 비율 줄 연결(있을 때만 키가 나온다).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ratio: Option<Ratio>,
}

/// 열 하나의 머리글과 역할 제안.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Column {
    /// 열 글자.
    pub column: String,
    /// 머리글 글.
    pub header: String,
    /// 머리글에서 추정한 역할.
    pub guess: Option<Role>,
    /// 열 짝에서 맡은 역할.
    pub role: Option<Role>,
}

/// 소계·합계 줄의 대조 결과 하나.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Check {
    /// 소계·합계 줄의 행 번호.
    pub row: u32,
    /// `SUBTOTAL` 또는 `TOTAL`.
    pub kind: RowKind,
    /// 견준 구간을 여는 행 번호.
    pub scope: Option<u32>,
    /// 금액 역할.
    pub role: Role,
    /// 파일에 적힌 값.
    pub declared: String,
    /// 다시 더한 값.
    pub expected: String,
    /// 다시 더한 값에서 적힌 값을 뺀 차이.
    pub difference: String,
}

/// 추정한 끝수 정책.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RoundingPolicy {
    /// 끝수 방식(`DOWN`·`HALF_UP`·`FLOOR`·`NONE`).
    pub rounding: &'static str,
    /// 끝수 단위(`NONE`이면 없음).
    pub quantum: Option<&'static str>,
    /// 합계 금액의 근거.
    pub total_basis: &'static str,
}

/// 끝수 추정 결과.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct RoundingReport {
    /// 추정한 정책. 정할 수 없으면 없음.
    pub policy: Option<RoundingPolicy>,
    /// 정책을 가릴 수 있었던 표본 수.
    pub samples: usize,
    /// 그 가운데 정책이 설명한 수.
    pub explained: usize,
}

/// 시트 합계 대조.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Totals {
    /// 시트 합계 줄에 적힌 합계 금액.
    pub declared_total: Option<String>,
    /// ITEM 합계 금액의 합.
    pub recomputed_total: Option<String>,
    /// 다시 더한 값에서 적힌 값을 뺀 차이.
    pub difference: Option<String>,
}

/// 찾은 점 하나.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Finding {
    /// 종류.
    pub kind: &'static str,
    /// 첫 행 또는 열 참조(`3:3`, `B:B`, 빈 글).
    #[serde(rename = "ref")]
    pub reference: String,
    /// 해당 수.
    pub detail: String,
}

/// 한 시트의 해석 결과.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ParsedSheet {
    /// 형식 이름.
    pub format: &'static str,
    /// `PARSED` 또는 `NEEDS_MAPPING`.
    pub status: &'static str,
    /// 시트 이름.
    pub sheet: String,
    /// 머리글 첫 행과 끝 행.
    pub header_rows: Option<[u32; 2]>,
    /// 머리글을 찾았는지(`FOUND`) 받았는지(`GIVEN`).
    pub header_source: Option<&'static str>,
    /// 역할에서 열 글자로의 열 짝.
    pub mapping: RoleMap<Option<String>>,
    /// 열 짝을 제안했는지(`PROPOSED`) 받았는지(`GIVEN`).
    pub mapping_source: &'static str,
    /// 열별 머리글과 역할.
    pub columns: Vec<Column>,
    /// 해석한 줄.
    pub rows: Vec<Row>,
    /// 소계·합계 대조.
    pub checks: Vec<Check>,
    /// 끝수 추정.
    pub rounding: RoundingReport,
    /// 시트 합계 대조.
    pub totals: Totals,
    /// 찾은 점.
    pub findings: Vec<Finding>,
}

/// 장부 줄의 몫별 단가.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UnitPrice {
    /// 재료비 단가.
    pub material: Option<String>,
    /// 노무비 단가.
    pub labor: Option<String>,
    /// 경비 단가.
    pub expense: Option<String>,
}

/// 장부 줄의 꼬리표.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Codes {
    /// 품목 코드.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// 관급(`owner`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub supply: Option<&'static str>,
    /// 별도계상(`elsewhere`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priced: Option<&'static str>,
    /// 잇지 못한 비율 줄(`unlinked`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ratio: Option<&'static str>,
}

/// 파일에 적힌 금액.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Declared {
    /// 재료비.
    pub material: Option<String>,
    /// 노무비.
    pub labor: Option<String>,
    /// 경비.
    pub expense: Option<String>,
    /// 합계.
    pub total: Option<String>,
}

/// 장부 줄의 출처.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Source {
    /// 가져온 파일 기록 ID.
    pub import_source: String,
    /// 시트 이름.
    pub sheet: String,
    /// 행 번호.
    pub row: u32,
}

/// 장부 줄의 비율 연결.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LineRatio {
    /// 비율로 셈하는 몫.
    pub component: String,
    /// 기준 금액의 몫.
    pub base_component: String,
    /// 율.
    pub rate: String,
    /// 기준 줄의 줄 키(정렬됨).
    pub base_keys: Vec<String>,
}

/// 장부 줄 하나.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LedgerLine {
    /// 줄 키.
    pub line_key: String,
    /// 제목 경로.
    pub path: Vec<String>,
    /// 품명.
    pub name: String,
    /// 규격(없으면 빈 글).
    pub spec: String,
    /// 단위(없으면 빈 글).
    pub unit: String,
    /// 수량.
    pub quantity: String,
    /// 몫별 단가.
    pub unit_price: UnitPrice,
    /// 금액 근거.
    pub price_basis: String,
    /// 비고(없으면 빈 글).
    pub note: String,
    /// 꼬리표.
    pub codes: Codes,
    /// 파일에 적힌 금액(금액 칸이 모두 비면 없음).
    pub declared: Option<Declared>,
    /// 출처.
    pub source: Source,
    /// 비율 연결(있을 때만 키가 나온다).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ratio: Option<LineRatio>,
}
