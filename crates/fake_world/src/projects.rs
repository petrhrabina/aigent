//! The made-up projects.

use std::path::Path;

use futures::channel::mpsc::UnboundedReceiver;
use page::Scope;
use project::{Error, Project, ProjectId, Store, checked_name};
use workspace::WorkspaceId;

use crate::pages::page;
use crate::{Data, FakeWorld};

fn known<'a>(data: &'a mut Data, id: &ProjectId) -> Result<&'a mut Project, Error> {
    let found = data.projects.iter_mut().find(|it| it.id == *id);
    found.ok_or_else(|| Error::Unknown(id.clone()))
}

/// The size of letters does not matter, as in the database.
fn refuse_taken(
    data: &Data,
    main: &Path,
    name: &str,
    own: Option<&ProjectId>,
) -> Result<(), Error> {
    let is_taken = data.projects.iter().any(|it| {
        it.main == main && Some(&it.id) != own && it.name.eq_ignore_ascii_case(name)
    });
    if is_taken {
        return Err(Error::Taken(name.to_string()));
    }
    Ok(())
}

impl FakeWorld {
    pub(crate) fn add_project(
        &self,
        workspace: &WorkspaceId,
        name: &str,
        description: &str,
    ) -> ProjectId {
        let mut data = self.data();
        let main = data.workspace(workspace).map(|(it, _)| it.cwd.clone());
        let main =
            main.unwrap_or_else(|error| panic!("the project {name}: {error}"));
        let project = Project {
            id: ProjectId::new(data.new_id("project")),
            main,
            name: name.to_string(),
            description: description.to_string(),
            archived: false,
        };
        let id = project.id.clone();
        data.projects.push(project);
        drop(data);
        self.set_pages(Scope::Project(id.clone()), Vec::new());
        id
    }

    pub(crate) fn archive_project_of_world(&self, project: &ProjectId) {
        for known in &mut self.data().projects {
            known.archived |= known.id == *project;
        }
    }
}

impl Store for FakeWorld {
    fn changed(&self) -> UnboundedReceiver<()> {
        self.projects_changed.subscribe()
    }

    fn list(&self, main: &Path) -> Result<Vec<Project>, Error> {
        let data = self.answer();
        let projects = data.projects.iter().filter(|it| it.main == main);
        Ok(projects.cloned().collect())
    }

    fn add(
        &self,
        main: &Path,
        name: &str,
        description: &str,
    ) -> Result<Project, Error> {
        let name = checked_name(name)?;
        let workspace = {
            let data = self.answer();
            refuse_taken(&data, main, name, None)?;
            match data.workspace_over(main) {
                Ok((workspace, _)) => workspace.id.clone(),
                Err(error) => panic!("the project {name}: {error}"),
            }
        };
        let id = self.add_project(&workspace, name, description.trim());
        // By the template that Aigent brings.
        let about = format!("## {name}\n\n{}", description.trim());
        let first = page("About the project", &about);
        self.set_pages(Scope::Project(id.clone()), vec![first]);
        self.projects_changed.send(&());
        known(&mut self.data(), &id).cloned()
    }

    fn rename(&self, id: &ProjectId, name: &str) -> Result<(), Error> {
        let name = checked_name(name)?;
        let mut data = self.answer();
        let main = known(&mut data, id)?.main.clone();
        refuse_taken(&data, &main, name, Some(id))?;
        known(&mut data, id)?.name = name.to_string();
        self.projects_changed.send(&());
        Ok(())
    }

    fn describe(&self, id: &ProjectId, description: &str) -> Result<(), Error> {
        let mut data = self.answer();
        known(&mut data, id)?.description = description.trim().to_string();
        self.projects_changed.send(&());
        Ok(())
    }

    fn set_archived(&self, id: &ProjectId, is_archived: bool) -> Result<(), Error> {
        let mut data = self.answer();
        known(&mut data, id)?.archived = is_archived;
        self.projects_changed.send(&());
        Ok(())
    }
}
