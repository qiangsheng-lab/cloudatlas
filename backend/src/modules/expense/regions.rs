//! Region markers are representative locations for a provider region, not facility addresses.
//! Alibaba billing IDs: https://help.aliyun.com/zh/user-center/developer-reference/common-region-id-reference
//! Public and historical regions: https://www.alibabacloud.com/help/en/ecs/user-guide/regions-and-zones
//! DCDN billing areas: https://www.alibabacloud.com/help/en/edge-security-acceleration/dcdn/product-overview/overview-7
//! Cross-border OSS traffic: https://www.alibabacloud.com/help/en/oss/transfer-acceleration-fees

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LocationKind {
    Region,
    BillingArea,
    CrossRegion,
    Global,
    Unspecified,
    Unrecognized,
}

#[derive(Debug, Serialize, PartialEq)]
pub(crate) struct Coordinates {
    pub lat: f64,
    pub lon: f64,
}

#[derive(Debug, Serialize)]
pub(crate) struct Location {
    pub location_kind: LocationKind,
    /// English display name retained for existing API clients.
    pub label: &'static str,
    pub label_zh: &'static str,
    pub coordinates: Option<Coordinates>,
}

impl Location {
    fn without_point(kind: LocationKind, en: &'static str, zh: &'static str) -> Self {
        Self {
            location_kind: kind,
            label: en,
            label_zh: zh,
            coordinates: None,
        }
    }
}

fn physical(provider: &str, code: &str) -> Option<Location> {
    // Identical region codes can name different cities at different providers.
    let (lat, lon, en, zh) = match (provider, code) {
        ("alibaba", "ap-northeast-1") => (35.68, 139.65, "Tokyo", "东京"),
        ("alibaba", "ap-northeast-2") => (37.57, 126.98, "Seoul", "首尔"),
        ("alibaba", "ap-south-1") => (19.08, 72.88, "Mumbai", "孟买"),
        ("alibaba", "ap-southeast-1") => (1.35, 103.82, "Singapore", "新加坡"),
        ("alibaba", "ap-southeast-2") => (-33.87, 151.21, "Sydney", "悉尼"),
        ("alibaba", "ap-southeast-3") => (3.139, 101.69, "Kuala Lumpur", "吉隆坡"),
        ("alibaba", "ap-southeast-5") => (-6.21, 106.85, "Jakarta", "雅加达"),
        ("alibaba", "ap-southeast-6") => (14.60, 120.98, "Manila", "马尼拉"),
        ("alibaba", "ap-southeast-7") => (13.76, 100.50, "Bangkok", "曼谷"),
        ("alibaba", "ap-southeast-8") => (1.49, 103.74, "Johor", "柔佛"),
        ("alibaba", "cn-beijing") => (39.90, 116.41, "Beijing", "北京"),
        ("alibaba", "cn-chengdu") => (30.57, 104.07, "Chengdu", "成都"),
        ("alibaba", "cn-fuzhou") => (26.07, 119.30, "Fuzhou", "福州"),
        ("alibaba", "cn-guangzhou") => (23.13, 113.26, "Guangzhou", "广州"),
        ("alibaba", "cn-hangzhou") => (30.27, 120.16, "Hangzhou", "杭州"),
        ("alibaba", "cn-hangzhou-finance") => {
            (30.27, 120.16, "Hangzhou (Finance)", "杭州（金融云）")
        }
        ("alibaba", "cn-heyuan") => (23.74, 114.70, "Heyuan", "河源"),
        ("alibaba", "cn-hongkong") => (22.32, 114.17, "Hong Kong", "中国香港"),
        ("alibaba", "cn-huhehaote") => (40.84, 111.75, "Hohhot", "呼和浩特"),
        ("alibaba", "cn-nanjing") => (32.06, 118.80, "Nanjing", "南京"),
        ("alibaba", "cn-north-2-gov-1") => (39.90, 116.41, "Beijing (Gov Cloud)", "北京（政务云）"),
        ("alibaba", "cn-qingdao") => (36.07, 120.38, "Qingdao", "青岛"),
        ("alibaba", "cn-shanghai") => (31.23, 121.47, "Shanghai", "上海"),
        ("alibaba", "cn-shanghai-finance-1") => {
            (31.23, 121.47, "Shanghai (Finance)", "上海（金融云）")
        }
        ("alibaba", "cn-shenzhen") => (22.54, 114.06, "Shenzhen", "深圳"),
        ("alibaba", "cn-shenzhen-finance-1") => {
            (22.54, 114.06, "Shenzhen (Finance)", "深圳（金融云）")
        }
        ("alibaba", "cn-wuhan-lr") => (30.59, 114.31, "Wuhan", "武汉"),
        ("alibaba", "cn-wulanchabu") => (40.99, 113.13, "Ulanqab", "乌兰察布"),
        ("alibaba", "cn-zhangjiakou") => (40.81, 114.88, "Zhangjiakou", "张家口"),
        ("alibaba", "cn-zhengzhou-jva") => (34.75, 113.63, "Zhengzhou", "郑州"),
        ("alibaba", "cn-zhongwei") => (37.51, 105.20, "Zhongwei", "中卫"),
        ("alibaba", "eu-central-1") => (50.11, 8.68, "Frankfurt", "法兰克福"),
        ("alibaba", "eu-west-1") => (51.51, -0.13, "London", "伦敦"),
        ("alibaba", "eu-west-2") => (48.86, 2.35, "Paris", "巴黎"),
        ("alibaba", "me-central-1") => (24.71, 46.68, "Riyadh", "利雅得"),
        ("alibaba", "me-east-1") => (25.20, 55.27, "Dubai", "迪拜"),
        ("alibaba", "na-south-1") => (20.59, -100.39, "Querétaro", "克雷塔罗"),
        ("alibaba", "sa-east-1") => (-23.55, -46.63, "São Paulo", "圣保罗"),
        ("alibaba", "us-east-1") => (39.04, -77.49, "Virginia", "弗吉尼亚"),
        ("alibaba", "us-west-1") => (37.39, -122.08, "Silicon Valley", "硅谷"),
        ("aws", "af-south-1") => (-33.9249, 18.4241, "Cape Town", "开普敦"),
        ("aws", "ap-east-1") => (22.3193, 114.1694, "Hong Kong", "中国香港"),
        ("aws", "ap-east-2") => (25.03, 121.57, "Taipei", "台北"),
        ("aws", "ap-northeast-1") => (35.6762, 139.6503, "Tokyo", "东京"),
        ("aws", "ap-northeast-2") => (37.5665, 126.9780, "Seoul", "首尔"),
        ("aws", "ap-northeast-3") => (34.6937, 135.5023, "Osaka", "大阪"),
        ("aws", "ap-south-1") => (19.0760, 72.8777, "Mumbai", "孟买"),
        ("aws", "ap-south-2") => (17.3850, 78.4867, "Hyderabad", "海得拉巴"),
        ("aws", "ap-southeast-1") => (1.3521, 103.8198, "Singapore", "新加坡"),
        ("aws", "ap-southeast-2") => (-33.8688, 151.2093, "Sydney", "悉尼"),
        ("aws", "ap-southeast-3") => (-6.21, 106.85, "Jakarta", "雅加达"),
        ("aws", "ap-southeast-4") => (-37.81, 144.96, "Melbourne", "墨尔本"),
        ("aws", "ap-southeast-5") => (3.139, 101.69, "Malaysia", "马来西亚"),
        ("aws", "ap-southeast-6") => (-36.85, 174.76, "New Zealand", "新西兰"),
        ("aws", "ap-southeast-7") => (13.76, 100.50, "Thailand", "泰国"),
        ("aws", "ca-central-1") => (45.5017, -73.5673, "Canada Central", "加拿大中部"),
        ("aws", "ca-west-1") => (51.04, -114.07, "Calgary", "卡尔加里"),
        ("aws", "cn-north-1") => (39.90, 116.41, "Beijing", "北京"),
        ("aws", "cn-northwest-1") => (37.51, 105.20, "Ningxia", "宁夏"),
        ("aws", "eu-central-1") => (50.1109, 8.6821, "Frankfurt", "法兰克福"),
        ("aws", "eu-central-2") => (47.38, 8.54, "Zürich", "苏黎世"),
        ("aws", "eu-north-1") => (59.3293, 18.0686, "Stockholm", "斯德哥尔摩"),
        ("aws", "eu-south-1") => (45.4654, 9.1859, "Milan", "米兰"),
        ("aws", "eu-south-2") => (41.65, -0.89, "Spain", "西班牙"),
        ("aws", "eu-west-1") => (53.3498, -6.2603, "Ireland", "爱尔兰"),
        ("aws", "eu-west-2") => (51.5074, -0.1278, "London", "伦敦"),
        ("aws", "eu-west-3") => (48.8566, 2.3522, "Paris", "巴黎"),
        ("aws", "il-central-1") => (32.08, 34.78, "Tel Aviv", "特拉维夫"),
        ("aws", "me-central-1") => (25.2048, 55.2708, "UAE", "阿联酋"),
        ("aws", "me-south-1") => (26.0667, 50.5577, "Bahrain", "巴林"),
        ("aws", "mx-central-1") => (20.59, -100.39, "Mexico (Central)", "墨西哥中部"),
        ("aws", "sa-east-1") => (-23.5505, -46.6333, "São Paulo", "圣保罗"),
        ("aws", "us-east-1") => (37.9268, -77.0177, "N. Virginia", "弗吉尼亚北部"),
        ("aws", "us-east-2") => (40.4173, -82.9071, "Ohio", "俄亥俄"),
        ("aws", "us-gov-east-1") => (39.96, -83.0, "GovCloud East", "美国政务云东部（俄亥俄）"),
        ("aws", "us-gov-west-1") => (45.84, -119.29, "GovCloud West", "美国政务云西部（俄勒冈）"),
        ("aws", "us-west-1") => (37.3382, -121.8863, "N. California", "加利福尼亚北部"),
        ("aws", "us-west-2") => (45.5051, -122.6750, "Oregon", "俄勒冈"),
        ("azure", "australiaeast") => (-33.8688, 151.2093, "Australia East", "澳大利亚东部"),
        ("azure", "australiasoutheast") => (
            -37.81,
            144.96,
            "Australia Southeast",
            "澳大利亚东南部（墨尔本）",
        ),
        ("azure", "brazilsouth") => (-23.5505, -46.6333, "Brazil South", "巴西南部"),
        ("azure", "canadacentral") => (43.65, -79.38, "Canada Central", "加拿大中部（多伦多）"),
        ("azure", "canadaeast") => (46.81, -71.21, "Canada East", "加拿大东部（魁北克市）"),
        ("azure", "centralindia") => (18.52, 73.86, "Central India", "印度中部（浦那）"),
        ("azure", "centralus") => (41.5908, -93.6208, "Central US", "美国中部"),
        ("azure", "eastasia") => (22.2670, 114.1880, "East Asia", "东亚（中国香港）"),
        ("azure", "eastus") => (37.3719, -79.8164, "East US", "美国东部"),
        ("azure", "eastus2") => (36.6681, -78.3889, "East US 2", "美国东部 2"),
        ("azure", "francecentral") => (48.86, 2.35, "France Central", "法国中部（巴黎）"),
        ("azure", "germanywestcentral") => (
            50.1109,
            8.6821,
            "Germany West Central",
            "德国中西部（法兰克福）",
        ),
        ("azure", "japaneast") => (35.6762, 139.6503, "Japan East", "日本东部"),
        ("azure", "japanwest") => (34.6939, 135.5022, "Japan West", "日本西部"),
        ("azure", "koreacentral") => (37.57, 126.98, "Korea Central", "韩国中部（首尔）"),
        ("azure", "northeurope") => (53.3478, -6.2597, "North Europe", "北欧（爱尔兰）"),
        ("azure", "norwayeast") => (59.91, 10.75, "Norway East", "挪威东部（奥斯陆）"),
        ("azure", "southeastasia") => (1.2834, 103.8607, "Southeast Asia", "东南亚（新加坡）"),
        ("azure", "southindia") => (13.08, 80.27, "South India", "印度南部（金奈）"),
        ("azure", "swedencentral") => (60.6749, 17.1422, "Sweden Central", "瑞典中部"),
        ("azure", "switzerlandnorth") => (47.38, 8.54, "Switzerland North", "瑞士北部（苏黎世）"),
        ("azure", "uksouth") => (51.51, -0.13, "UK South", "英国南部（伦敦）"),
        ("azure", "ukwest") => (51.48, -3.18, "UK West", "英国西部（卡迪夫）"),
        ("azure", "westeurope") => (52.3667, 4.9000, "West Europe", "西欧（荷兰）"),
        ("azure", "westindia") => (19.08, 72.88, "West India", "印度西部（孟买）"),
        ("azure", "westus") => (37.7837, -122.4089, "West US", "美国西部"),
        ("azure", "westus2") => (47.2330, -119.8520, "West US 2", "美国西部 2"),
        ("azure", "westus3") => (33.4484, -112.0740, "West US 3", "美国西部 3"),
        ("gcp", "asia-east1") => (24.0518, 120.5161, "Taiwan", "中国台湾"),
        ("gcp", "asia-east2") => (22.3193, 114.1694, "Hong Kong", "中国香港"),
        ("gcp", "asia-northeast1") => (35.6762, 139.6503, "Tokyo", "东京"),
        ("gcp", "asia-northeast2") => (34.69, 135.50, "Osaka", "大阪"),
        ("gcp", "asia-northeast3") => (37.5665, 126.9780, "Seoul", "首尔"),
        ("gcp", "asia-south1") => (19.0760, 72.8777, "Mumbai", "孟买"),
        ("gcp", "asia-south2") => (28.61, 77.21, "Delhi", "德里"),
        ("gcp", "asia-southeast1") => (1.3521, 103.8198, "Singapore", "新加坡"),
        ("gcp", "asia-southeast2") => (-6.2146, 106.8451, "Jakarta", "雅加达"),
        ("gcp", "australia-southeast1") => (-33.8688, 151.2093, "Sydney", "悉尼"),
        ("gcp", "australia-southeast2") => (-37.81, 144.96, "Melbourne", "墨尔本"),
        ("gcp", "europe-central2") => (52.23, 21.01, "Warsaw", "华沙"),
        ("gcp", "europe-north1") => (60.5693, 27.1878, "Finland", "芬兰"),
        ("gcp", "europe-southwest1") => (40.42, -3.70, "Madrid", "马德里"),
        ("gcp", "europe-west1") => (50.4501, 3.8181, "Belgium", "比利时"),
        ("gcp", "europe-west2") => (51.5074, -0.1278, "London", "伦敦"),
        ("gcp", "europe-west3") => (50.1109, 8.6821, "Frankfurt", "法兰克福"),
        ("gcp", "europe-west4") => (52.3667, 5.3833, "Netherlands", "荷兰"),
        ("gcp", "europe-west6") => (47.3769, 8.5417, "Zürich", "苏黎世"),
        ("gcp", "europe-west8") => (45.46, 9.19, "Milan", "米兰"),
        ("gcp", "europe-west9") => (48.86, 2.35, "Paris", "巴黎"),
        ("gcp", "northamerica-northeast1") => (45.5017, -73.5673, "Montréal", "蒙特利尔"),
        ("gcp", "northamerica-northeast2") => (43.6532, -79.3832, "Toronto", "多伦多"),
        ("gcp", "southamerica-east1") => (-23.5505, -46.6333, "São Paulo", "圣保罗"),
        ("gcp", "southamerica-west1") => (-33.45, -70.67, "Santiago", "圣地亚哥"),
        ("gcp", "us-central1") => (41.2619, -95.8608, "Iowa", "艾奥瓦"),
        ("gcp", "us-east1") => (33.19, -80.01, "South Carolina", "南卡罗来纳"),
        ("gcp", "us-east4") => (38.9072, -77.0369, "N. Virginia", "弗吉尼亚北部"),
        ("gcp", "us-east5") => (39.96, -83.00, "Columbus", "哥伦布"),
        ("gcp", "us-south1") => (32.78, -96.80, "Dallas", "达拉斯"),
        ("gcp", "us-west1") => (45.5946, -121.1787, "Oregon", "俄勒冈"),
        ("gcp", "us-west2") => (34.0522, -118.2437, "Los Angeles", "洛杉矶"),
        ("gcp", "us-west3") => (40.7608, -111.8910, "Salt Lake City", "盐湖城"),
        ("gcp", "us-west4") => (36.1699, -115.1398, "Las Vegas", "拉斯维加斯"),
        _ => return None,
    };
    Some(Location {
        location_kind: LocationKind::Region,
        label: en,
        label_zh: zh,
        coordinates: Some(Coordinates { lat, lon }),
    })
}

// These are pricing areas only on CDN/DCDN bills. In other products, e.g. "NA"
// may be a placeholder. The report keeps those separate even when both occur.
pub(crate) const CDN_AREAS: &[(&str, &str, &str)] = &[
    ("CN", "Chinese mainland", "中国内地"),
    ("NA", "North America", "北美"),
    ("EU", "Europe", "欧洲"),
    ("AP1", "Asia Pacific 1", "亚太一区"),
    ("AP2", "Asia Pacific 2", "亚太二区"),
    ("AP3", "Asia Pacific 3", "亚太三区"),
    ("SA", "South America", "南美"),
    ("MEAA", "Middle East and Africa", "中东和非洲"),
];

pub(crate) fn locate(provider: &str, region: &str, cdn_area: bool) -> Location {
    use LocationKind::*;
    let provider = provider.trim().to_ascii_lowercase();
    let provider = match provider.as_str() {
        "aliyun" | "alicloud" => "alibaba",
        other => other,
    };
    let code = region.trim().to_ascii_lowercase();
    match code.as_str() {
        "" | "-" | "n/a" | "unknown" | "unspecified" => {
            return Location::without_point(Unspecified, "Region not provided", "账单未提供地域");
        }
        "global" => return Location::without_point(Global, "Global", "全球"),
        "global-common" if provider == "alibaba" => {
            return Location::without_point(Global, "Global", "全球");
        }
        "chinese-mainland" if provider == "alibaba" => {
            return Location::without_point(BillingArea, "Chinese mainland", "中国内地");
        }
        "acc_m2o_o2m" if provider == "alibaba" => {
            return Location::without_point(
                CrossRegion,
                "Chinese mainland ↔ overseas",
                "中国内地 ↔ 海外",
            );
        }
        _ => {}
    }
    if provider == "alibaba" && cdn_area {
        if let Some((_, en, zh)) = CDN_AREAS
            .iter()
            .find(|(id, _, _)| id.eq_ignore_ascii_case(&code))
        {
            return Location::without_point(BillingArea, en, zh);
        }
    }
    if let Some(place) = physical(provider, &code) {
        return place;
    }
    // Some exports contain an availability zone instead of a region. Remove
    // just the zone letter and only accept a known region of the same provider.
    if matches!(provider, "aws" | "alibaba" | "gcp")
        && code.ends_with(|c: char| c.is_ascii_lowercase())
    {
        let base = &code[..code.len() - 1];
        if let Some(parent) = base
            .strip_suffix('-')
            .or_else(|| base.ends_with(|c: char| c.is_ascii_digit()).then_some(base))
        {
            if let Some(place) = physical(provider, parent) {
                return place;
            }
        }
    }
    Location::without_point(Unrecognized, "Unrecognized region code", "未识别的地域代码")
}

#[derive(sqlx::FromRow, Deserialize)]
pub(crate) struct RegionSpend {
    pub region: String,
    pub cloud_type: String,
    pub cdn_area: bool,
    pub resource_count: i64,
    pub total_cost: f64,
}

pub(crate) fn region_report(
    rows: &[RegionSpend],
    start_date: NaiveDate,
    end_date: NaiveDate,
) -> Value {
    let grand_total: f64 = rows.iter().map(|r| r.total_cost).sum();

    let expenses: Vec<Value> = rows
        .iter()
        .map(|r| {
            let cost = r.total_cost;
            let location = locate(&r.cloud_type, &r.region, r.cdn_area);
            json!({
                "region":         r.region,
                "cloud_type":     r.cloud_type,
                "total_cost":     (cost * 100.0).round() / 100.0,
                "resource_count": r.resource_count,
                "pct":            if grand_total > 0.0 { (cost / grand_total * 1000.0).round() / 10.0 } else { 0.0 },
                "coordinates":    location.coordinates,
                "location_kind":  location.location_kind,
                "label":          location.label,
                "label_zh":       location.label_zh,
            })
        })
        .collect();

    json!({
        "expenses":    expenses,
        "total_cost":  (grand_total * 100.0).round() / 100.0,
        "start_date":  start_date.to_string(),
        "end_date":    end_date.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_provider_determines_what_the_same_region_code_means() {
        assert_eq!(locate("alibaba", "eu-west-1", false).label, "London");
        assert_eq!(locate("aws", "eu-west-1", false).label, "Ireland");
        assert_eq!(locate("alibaba", "ap-southeast-5", false).label, "Jakarta");
        assert_eq!(locate("aws", "ap-southeast-5", false).label, "Malaysia");
        assert_eq!(locate("alibaba", "me-central-1", false).label, "Riyadh");
        assert_eq!(locate("aws", "me-central-1", false).label, "UAE");
        assert_eq!(
            locate("azure", "eu-west-1", false).location_kind,
            LocationKind::Unrecognized
        );
    }

    #[test]
    fn alibaba_regions_and_zones_have_bilingual_names_and_real_coordinates() {
        for code in [
            "cn-hongkong",
            "cn-beijing",
            "cn-hangzhou",
            "cn-shanghai",
            "cn-shenzhen",
            "cn-zhangjiakou",
            "cn-wulanchabu",
            "cn-qingdao",
            "ap-southeast-1",
            "ap-southeast-5",
            "ap-northeast-1",
            "us-west-1",
            "us-east-1",
            "eu-central-1",
            "eu-west-1",
        ] {
            let place = locate("alibaba", code, false);
            assert_eq!(place.location_kind, LocationKind::Region, "{code}");
            let point = place.coordinates.unwrap();
            assert!(
                point.lat.abs() <= 90.0
                    && point.lon.abs() <= 180.0
                    && (point.lat != 0.0 || point.lon != 0.0)
            );
            assert!(!place.label_zh.is_ascii());
        }
        let hk = locate("aliyun", " CN-HONGKONG-B ", false);
        assert_eq!(hk.label_zh, "中国香港");
        assert_eq!(
            hk.coordinates,
            Some(Coordinates {
                lat: 22.32,
                lon: 114.17
            })
        );
        assert_eq!(locate("aws", "eu-west-1a", false).label, "Ireland");
        assert_eq!(locate("gcp", "europe-west2-b", false).label, "London");
        assert!(locate("alibaba", "cn-hongkong-extra", false)
            .coordinates
            .is_none());
    }

    #[test]
    fn area_codes_global_charges_and_missing_input_do_not_create_markers() {
        for (code, en, _) in CDN_AREAS {
            let area = locate("alibaba", code, true);
            assert_eq!(area.label, *en);
            assert_eq!(area.location_kind, LocationKind::BillingArea);
            assert!(area.coordinates.is_none());
        }
        for (code, kind) in [
            ("", LocationKind::Unspecified),
            (" - ", LocationKind::Unspecified),
            ("global", LocationKind::Global),
            ("global-common", LocationKind::Global),
            ("chinese-mainland", LocationKind::BillingArea),
            ("acc_m2o_o2m", LocationKind::CrossRegion),
            ("NA", LocationKind::Unrecognized),
            ("future-1", LocationKind::Unrecognized),
        ] {
            let location = locate("alibaba", code, false);
            assert_eq!(location.location_kind, kind);
            assert!(location.coordinates.is_none());
        }
        assert!(locate("alibaba", "us-central1", false)
            .coordinates
            .is_none());
        assert_eq!(
            locate("aws", "NA", true).location_kind,
            LocationKind::Unrecognized
        );
    }
}
