use serde::{Deserialize, Serialize};

text_enum! {
    /// Rolga beriladigan imkoniyat.
    Capability {
        ManageUsers => "manage_users",
        ManageLayers => "manage_layers",
        EditFeatures => "edit_features",
    }
}

impl Capability {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::ManageUsers => "Foydalanuvchi va rollarni boshqarish",
            Self::ManageLayers => "Qatlamlarni boshqarish",
            Self::EditFeatures => "Obyektlarni tahrirlash",
        }
    }
}

text_enum! {
    /// Qatlamni kim ko'ra oladi.
    Visibility {
        Public => "public",
        Authenticated => "authenticated",
        Restricted => "restricted",
    }
}

impl Visibility {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Public => "Hammaga ochiq",
            Self::Authenticated => "Tizimga kirganlarga",
            Self::Restricted => "Tanlangan rollarga",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Role {
    pub id: i64,
    pub name: String,
    pub capabilities: Vec<Capability>,
    /// Tizim roli: o'chirib yoki o'zgartirib bo'lmaydi.
    pub builtin: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoleInput {
    pub name: String,
    pub capabilities: Vec<Capability>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct User {
    pub id: i64,
    pub username: String,
    pub full_name: String,
    pub role_id: i64,
    pub role_name: String,
    pub active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewUser {
    pub username: String,
    pub full_name: String,
    pub password: String,
    pub role_id: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UserPatch {
    pub full_name: Option<String>,
    pub password: Option<String>,
    pub role_id: Option<i64>,
    pub active: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Credentials {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PasswordChange {
    pub current: String,
    pub new: String,
}

/// Joriy foydalanuvchi.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Profile {
    pub username: String,
    pub full_name: String,
    pub role_name: String,
    pub capabilities: Vec<Capability>,
}

impl Profile {
    #[must_use]
    pub fn can(&self, capability: Capability) -> bool {
        self.capabilities.contains(&capability)
    }
}

/// `Restricted` qatlam uchun rolga berilgan ruxsat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grant {
    pub role_id: i64,
    pub can_edit: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditEntry {
    pub id: i64,
    pub at: String,
    pub username: Option<String>,
    pub action: String,
    pub target: String,
}
