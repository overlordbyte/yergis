use std::{net::SocketAddr, path::PathBuf};

use clap::Args;

/// Server sozlamalari: buyruq qatori yoki muhit o'zgaruvchilari orqali.
#[derive(Debug, Clone, Args)]
pub struct Config {
    #[arg(long, env = "DATABASE_URL", hide_env_values = true)]
    pub database_url: String,

    #[arg(long, env = "YERGIS_LISTEN", default_value = "127.0.0.1:8080")]
    pub listen: SocketAddr,

    #[arg(long, env = "YERGIS_MAX_CONNECTIONS", default_value_t = 20)]
    pub max_connections: u32,

    /// Birinchi ishga tushishda `admin` uchun parol; berilmasa, tasodifiy yaratiladi
    #[arg(long, env = "YERGIS_ADMIN_PASSWORD", hide_env_values = true)]
    pub admin_password: Option<String>,

    /// Sessiya cookie'sini faqat HTTPS orqali yuborish (production uchun yoqing)
    #[arg(long, env = "YERGIS_SECURE_COOKIE")]
    pub secure_cookie: bool,

    /// Tile kesh hajmi, megabayt
    #[arg(long, env = "YERGIS_TILE_CACHE_MB", default_value_t = 256)]
    pub tile_cache_mb: u64,

    /// Bazani boshqa dastur o'zgartirsa, kesh shuncha soniyada yangilanadi
    #[arg(long, env = "YERGIS_TILE_CACHE_TTL", default_value_t = 60)]
    pub tile_cache_ttl: u64,

    /// Import qilinadigan faylning eng katta hajmi, megabayt
    #[arg(long, env = "YERGIS_MAX_UPLOAD_MB", default_value_t = 256)]
    pub max_upload_mb: usize,

    /// O'z asos xaritangiz: MBTiles fayli (Planetiler natijasi yoki raster). `basemap_url` o'rniga ishlatiladi
    #[arg(long, env = "YERGIS_BASEMAP_FILE")]
    pub basemap_file: Option<PathBuf>,

    /// Tashqi raster asos xarita shabloni; bo'sh qiymat uni o'chiradi
    #[arg(
        long,
        env = "YERGIS_BASEMAP_URL",
        default_value = "https://tile.openstreetmap.org/{z}/{x}/{y}.png"
    )]
    pub basemap_url: String,

    #[arg(long, env = "YERGIS_BASEMAP_ATTRIBUTION", default_value = "© OpenStreetMap contributors")]
    pub basemap_attribution: String,

    /// GeoTIFF/COG fayllar turadigan papka: ulardan rastr qatlam yaratiladi
    #[arg(long, env = "YERGIS_RASTER_DIR")]
    pub raster_dir: Option<PathBuf>,

    /// LDAP yoki Active Directory manzili, masalan `ldaps://ad.tashkilot.uz`
    #[arg(long, env = "YERGIS_LDAP_URL", requires = "ldap_user")]
    pub ldap_url: Option<String>,

    /// Kirish nomi shabloni: `uid={username},ou=people,dc=tashkilot,dc=uz` yoki AD uchun `{username}@tashkilot.uz`
    #[arg(long, env = "YERGIS_LDAP_USER")]
    pub ldap_user: Option<String>,

    /// LDAP orqali birinchi marta kirgan foydalanuvchiga beriladigan rol
    #[arg(long, env = "YERGIS_LDAP_ROLE", default_value = "Kuzatuvchi")]
    pub ldap_role: String,

    /// `/metrics` uchun Bearer token; berilmasa, ko'rsatkichlar yopiq
    #[arg(long, env = "YERGIS_METRICS_TOKEN", hide_env_values = true)]
    pub metrics_token: Option<String>,
}
