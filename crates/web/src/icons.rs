//! YerGIS ikonkalari: 24×24 to'r, 1,6 qalinlikdagi chiziq. Rangni atrofidagi matndan oladi.

use leptos::prelude::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Add,
    Area,
    Back,
    Browser,
    Buffer,
    Centroid,
    Close,
    Cube,
    Cursor,
    Dissolve,
    Distance,
    Download,
    Edit,
    Eye,
    File,
    Folder,
    Forward,
    Globe,
    Group,
    History,
    Hull,
    Info,
    Intersect,
    Label,
    Layers,
    Lines,
    Lock,
    Merge,
    Moon,
    More,
    Object,
    Point,
    Polygon,
    Print,
    Raster,
    Route,
    Search,
    Settings,
    Split,
    Sun,
    Table,
    Tools,
    User,
    Users,
    ZoomIn,
    ZoomLayer,
    ZoomOut,
}

impl Icon {
    const fn path(self) -> &'static str {
        match self {
            Self::Add => "M12 5v14M5 12h14",
            Self::Area => "M4 20V6l8-2 8 5v11ZM4 11h3M4 15h5M9 20v-3M14 20v-5",
            Self::Back => "M20 12H5M11 6l-6 6 6 6",
            Self::Browser => "M4 5h6l2 2h8v12H4ZM4 11h16",
            Self::Buffer => {
                "M12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6ZM12 3.500a8.500 8.500 0 1 0 0 17 8.500 8.500 0 0 0 0-17Z"
            }
            Self::Centroid => "M4 8l9-4 7 7-4 9H6ZM12 11v3M10.500 12.500h3",
            Self::Close => "M6 6l12 12M18 6 6 18",
            Self::Cube => "M12 3l8 4.500v9L12 21l-8-4.500v-9ZM12 12l8-4.500M12 12v9M12 12 4 7.500",
            Self::Cursor => "M6 3l13 8-6 1.500L10 19Z",
            Self::Dissolve => "M4 4h9v5h7v11h-9v-5H4ZM11 9h2M11 11v2M13 13v2",
            Self::Distance => "M3 16 16 3l5 5L8 21ZM7 12l2 2M10 9l3 3M13 6l2 2",
            Self::Download => "M12 4v11M7 11l5 5 5-5M5 20h14",
            Self::Edit => "M4 20l1-4L16 5l3 3L8 19ZM14 7l3 3",
            Self::Eye => {
                "M2.500 12S6 5.500 12 5.500 21.500 12 21.500 12 18 18.500 12 18.500 2.500 12 2.500 12ZM12 9.500a2.500 2.500 0 1 0 0 5 2.500 2.500 0 0 0 0-5Z"
            }
            Self::File => "M6 3h8l4 4v14H6ZM14 3v4h4",
            Self::Folder => "M3 6h6l2 2h10v11H3Z",
            Self::Forward => "M4 12h15M13 6l6 6-6 6",
            Self::Globe => {
                "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18ZM3 12h18M12 3c3 3 3.500 6 3.500 9s-.5 6-3.500 9c-3-3-3.500-6-3.500-9S9 6 12 3Z"
            }
            Self::Group => "M3 6h6l2 2h10v11H3ZM12 11v5M9.500 13.500h5",
            Self::History => "M4 12a8 8 0 1 0 2.500-5.800M4 4v4h4M12 8v4.500l3 2",
            Self::Hull => "M12 3l8 6-3 11H7L4 9ZM12 9v.01M9 14v.01M14.500 14.500v.01",
            Self::Info => "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18ZM12 11v6M12 7.500v.01",
            Self::Intersect => "M4 4h11v11H4ZM9 9h11v11H9Z",
            Self::Label => "M5 19 11 4h2l6 15M7.500 13h9",
            Self::Layers => {
                "M12 4l9 4.500-9 4.500-9-4.500ZM3 12.500l9 4.500 9-4.500M3 16.500l9 4.500 9-4.500"
            }
            Self::Lines => "M4 18l5-9 5 5 6-10M4 18v.01M20 4v.01",
            Self::Lock => "M6 11h12v9H6ZM8.500 11V8a3.500 3.500 0 0 1 7 0v3",
            Self::Merge => "M4 5h7v14H4ZM13 5h7v14h-7M8 12h8M13.500 9.500 16 12l-2.500 2.500",
            Self::Moon => "M19 14.500A8 8 0 0 1 9.500 5 8 8 0 1 0 19 14.500Z",
            Self::More => "M12 6v.01M12 12v.01M12 18v.01",
            Self::Object => "M4 5h16v14H4ZM8 9.500h3M8 14.500h3M14 9.500h2M14 14.500h2",
            Self::Point => {
                "M12 21s6.500-6.200 6.500-11a6.500 6.500 0 0 0-13 0c0 4.800 6.500 11 6.500 11ZM12 8a2 2 0 1 0 0 4 2 2 0 0 0 0-4Z"
            }
            Self::Polygon => "M5 8l8-4 7 6-3 9H7Z",
            Self::Print => "M7 9V4h10v5M5 9h14v7h-3M8 16H5M8 13h8v7H8Z",
            Self::Raster => "M4 5h16v14H4ZM4 16l5-5 4 4 3-3 4 4M15.500 8.500v.01",
            Self::Route => {
                "M6 15a2.500 2.500 0 1 0 0 5 2.500 2.500 0 0 0 0-5ZM18 4a2.500 2.500 0 1 0 0 5 2.500 2.500 0 0 0 0-5ZM8.500 17.500H15a3 3 0 0 0 0-6H9a3 3 0 0 1 0-6h6.500"
            }
            Self::Search => "M10.500 4a6.500 6.500 0 1 0 0 13 6.500 6.500 0 0 0 0-13ZM15.500 15.500 20 20",
            Self::Settings => "M4 7h9M17 7h3M4 17h3M11 17h9M15 5v4M9 15v4",
            Self::Split => "M4 6h16v12H4ZM14 3l-4 18",
            Self::Sun => {
                "M12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8ZM12 3v2M12 19v2M3 12h2M19 12h2M5.600 5.600 7 7M17 17l1.400 1.400M5.600 18.400 7 17M17 7l1.400-1.400"
            }
            Self::Table => "M4 5h16v14H4ZM4 10h16M4 14.500h16M10 10v9",
            Self::Tools => {
                "M14.500 6.500a4 4 0 0 1 5-1L17 8l1 1 2.500-2.500a4 4 0 0 1-5.500 5L8 18.500 5.500 16l7-7a4 4 0 0 1 2-2.500Z"
            }
            Self::User => {
                "M12 4a4 4 0 1 0 0 8 4 4 0 0 0 0-8ZM4.500 20c.8-4 3.800-5.500 7.500-5.500s6.700 1.500 7.500 5.500"
            }
            Self::Users => {
                "M9 5a3.500 3.500 0 1 0 0 7 3.500 3.500 0 0 0 0-7ZM2.500 19c.7-3.500 3.200-5 6.500-5s5.800 1.500 6.500 5M16 5.500a3.200 3.200 0 0 1 0 6.200M18 14.500c1.900.7 3.100 2.200 3.500 4.500"
            }
            Self::ZoomIn => {
                "M10.500 4a6.500 6.500 0 1 0 0 13 6.500 6.500 0 0 0 0-13ZM15.500 15.500 20 20M10.500 8v5M8 10.500h5"
            }
            Self::ZoomLayer => "M4 8V4h4M16 4h4v4M20 16v4h-4M8 20H4v-4M12 8l4.500 4-4.500 4-4.500-4Z",
            Self::ZoomOut => {
                "M10.500 4a6.500 6.500 0 1 0 0 13 6.500 6.500 0 0 0 0-13ZM15.500 15.500 20 20M8 10.500h5"
            }
        }
    }

    pub fn view(self) -> impl IntoView {
        view! { <svg class="ico" viewBox="0 0 24 24" aria-hidden="true"><path d=self.path()/></svg> }
    }
}
