#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Locale {
    #[default]
    En,
    Ru,
}

macro_rules! dictionary {
    ($($key:ident: $en:literal, $ru:literal;)+) => {
        #[derive(Clone, Copy)]
        pub(crate) enum Text { $($key,)+ }

        impl Locale {
            pub(crate) const fn text(self, key: Text) -> &'static str {
                match (self, key) {
                    $((Self::En, Text::$key) => $en,
                      (Self::Ru, Text::$key) => $ru,)+
                }
            }
        }
    };
}

dictionary! {
    Projects: "Projects", "Проекты";
    OpenFolder: "Open folder…", "Открыть папку…";
    ChooseFolder: "Select folder", "Выбрать папку";
    NoProjects: "No projects yet", "Проектов пока нет";
    LoadingProjects: "Loading projects…", "Загружаем проекты…";
    OpeningProject: "Opening project…", "Открываем проект…";
    Welcome: "Open a project to get started", "Откройте проект, чтобы начать";
    WelcomeHint: "Select a local folder or switch to a recent project.", "Выберите папку на диске или переключитесь на недавний проект.";
    NoBoards: "No boards in this project", "В этом проекте пока нет досок";
    FolderOnly: "Project folder selected", "Папка проекта выбрана";
    Boards: "Boards", "Доски";
    Tasks: "Tasks", "Задачи";
    SwitchToLight: "Light", "Светлая";
    SwitchToDark: "Dark", "Тёмная";
    ZoomIn: "Zoom in", "Увеличить масштаб";
    ZoomOut: "Zoom out", "Уменьшить масштаб";
    ZoomReset: "Reset zoom", "Сбросить масштаб";
    ProjectError: "Could not load project", "Не удалось загрузить проект";
    RegistryError: "Could not load projects", "Не удалось загрузить проекты";
    PickerError: "Could not select a folder", "Не удалось выбрать папку";
}

impl Locale {
    pub(crate) const fn toggle(self) -> Self {
        match self {
            Self::En => Self::Ru,
            Self::Ru => Self::En,
        }
    }

    pub(crate) const fn code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Ru => "ru",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_translations_without_falling_back() {
        assert_eq!(Locale::En.text(Text::Projects), "Projects");
        assert_eq!(Locale::En.toggle().text(Text::Projects), "Проекты");
        assert_eq!(Locale::Ru.toggle().code(), "en");
    }
}
