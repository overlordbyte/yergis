use std::{collections::HashSet, future::Future, time::Duration};

use leptos::{prelude::*, task::spawn_local};
use yergis_core::{Capability, Layer, Profile, Role};

use crate::api;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toast {
    pub text: String,
    pub is_error: bool,
}

/// Butun ilova uchun umumiy holat.
#[derive(Clone, Copy)]
pub struct App {
    pub profile: RwSignal<Option<Profile>>,
    pub layers: RwSignal<Vec<Layer>>,
    /// Foydalanuvchi o'chirib qo'ygan tugunlar.
    pub hidden: RwSignal<HashSet<i64>>,
    /// Asos xarita manbasi, chop etilganda ham ko'rsatilishi shart.
    pub attribution: RwSignal<String>,
    pub version: RwSignal<String>,
    /// Rollar ro'yxati: qatlam ruxsatlari va foydalanuvchilar sahifasi uchun.
    pub roles: RwSignal<Vec<Role>>,
    pub login_open: RwSignal<bool>,
    pub toast: RwSignal<Option<Toast>>,
}

impl App {
    pub fn provide() -> Self {
        let app = Self {
            profile: RwSignal::new(None),
            layers: RwSignal::new(Vec::new()),
            hidden: RwSignal::new(HashSet::new()),
            attribution: RwSignal::new(String::new()),
            version: RwSignal::new(String::new()),
            roles: RwSignal::new(Vec::new()),
            login_open: RwSignal::new(false),
            toast: RwSignal::new(None),
        };
        provide_context(app);
        app
    }

    pub fn get() -> Self {
        expect_context()
    }

    /// Amalni ishga tushiradi, xatosini foydalanuvchiga ko'rsatadi.
    pub fn run(self, task: impl Future<Output = api::Result<()>> + 'static) {
        spawn_local(async move {
            if let Err(error) = task.await {
                self.show(error, true);
            }
        });
    }

    pub fn notify(self, text: &str) {
        self.show(text.to_owned(), false);
    }

    fn show(self, text: String, is_error: bool) {
        let toast = Toast { text, is_error };
        self.toast.set(Some(toast.clone()));
        let clear = move || {
            if self.toast.get_untracked().as_ref() == Some(&toast) {
                self.toast.set(None);
            }
        };
        set_timeout(clear, Duration::from_secs(5));
    }

    pub async fn reload_layers(self) -> api::Result<()> {
        self.layers.set(api::get("/layers").await?);
        Ok(())
    }

    /// Kirish yoki chiqishdan keyin huquqlar va qatlamlarni yangilaydi.
    pub async fn reload_session(self) -> api::Result<()> {
        self.profile.set(api::get("/auth/me").await?);
        self.reload_layers().await?;
        self.reload_roles().await
    }

    pub async fn reload_roles(self) -> api::Result<()> {
        let can_read = untrack(|| self.can(Capability::ManageLayers) || self.can(Capability::ManageUsers));
        self.roles.set(if can_read { api::get("/roles").await? } else { Vec::new() });
        Ok(())
    }

    /// `SelectField` uchun rol variantlari.
    pub fn role_options(self) -> Vec<(String, String)> {
        self.roles.with(|roles| roles.iter().map(|role| (role.id.to_string(), role.name.clone())).collect())
    }

    /// Guruhlar: ota tugun tanlash uchun.
    pub fn group_options(self, except: Option<i64>) -> Vec<(String, String)> {
        let mut options = vec![(String::new(), "Guruhsiz".to_owned())];
        self.layers.with(|layers| {
            let groups = layers.iter().filter(|layer| layer.is_group() && Some(layer.id) != except);
            options.extend(groups.map(|layer| (layer.id.to_string(), layer.title.clone())));
        });
        options
    }

    pub fn can(self, capability: Capability) -> bool {
        self.profile.with(|profile| profile.as_ref().is_some_and(|profile| profile.can(capability)))
    }
}

/// Daraxt tartibidagi tugun.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub layer: Layer,
    pub depth: usize,
    /// O'zi va barcha ota guruhlari yoqilganmi.
    pub shown: bool,
}

/// Qatlamlarni daraxt tartibida yoyadi. Otasi ko'rinmaydigan tugun ildizga chiqadi.
pub fn flatten(layers: &[Layer], hidden: &HashSet<i64>) -> Vec<Node> {
    fn visit(layers: &[Layer], hidden: &HashSet<i64>, parent: &Node, nodes: &mut Vec<Node>) {
        for layer in layers.iter().filter(|layer| layer.parent_id == Some(parent.layer.id)) {
            let shown = parent.shown && !hidden.contains(&layer.id);
            let node = Node { layer: layer.clone(), depth: parent.depth + 1, shown };
            nodes.push(node.clone());
            visit(layers, hidden, &node, nodes);
        }
    }
    let known: HashSet<i64> = layers.iter().map(|layer| layer.id).collect();
    let mut nodes = Vec::with_capacity(layers.len());
    for layer in layers.iter().filter(|layer| layer.parent_id.is_none_or(|id| !known.contains(&id))) {
        let node = Node { layer: layer.clone(), depth: 0, shown: !hidden.contains(&layer.id) };
        nodes.push(node.clone());
        visit(layers, hidden, &node, &mut nodes);
    }
    nodes
}
