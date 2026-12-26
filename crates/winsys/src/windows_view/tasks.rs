//! Scheduled tasks through the Task Scheduler service. Without administrator
//! rights only the tasks this user may read are returned; folders that can't
//! be read are listed in the coverage.

use residue_core::system::*;
use windows::core::{Interface, BSTR};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::TaskScheduler::{
    IExecAction, ITaskFolder, ITaskService, TaskScheduler, TASK_ACTION_EXEC, TASK_ACTION_TYPE,
    TASK_ENUM_HIDDEN,
};
use windows::Win32::System::Variant::VARIANT;

use super::com::Com;

const MAX_DEPTH: usize = 12;

pub fn read() -> Result<Read<TaskEntry>, SourceError> {
    let _com = Com::init();
    let failed =
        |e: windows::core::Error| SourceError::new(format!("Task Scheduler: {}", e.message()));
    // SAFETY: COM is on for this thread, and every argument outlives its call.
    let root = unsafe {
        let svc: ITaskService =
            CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER).map_err(failed)?;
        let none = VARIANT::default();
        svc.Connect(&none, &none, &none, &none).map_err(failed)?;
        svc.GetFolder(&BSTR::from("\\")).map_err(failed)?
    };
    let mut out = Read::default();
    folder(&root, 0, &mut out);
    Ok(out)
}

fn folder(f: &ITaskFolder, depth: usize, out: &mut Read<TaskEntry>) {
    // SAFETY: calls on a live COM object; lists count from 1.
    let (name, tasks, folders) = unsafe {
        let name = f.Path().map(|b| String::from_utf16_lossy(&b));
        let tasks = f.GetTasks(TASK_ENUM_HIDDEN.0).map(|all| {
            let n = all.Count().unwrap_or(0);
            let one = |i| (i, all.get_Item(&VARIANT::from(i)));
            (1..=n).map(one).collect::<Vec<_>>()
        });
        let folders = f.GetFolders(0).map(|all| {
            let n = all.Count().unwrap_or(0);
            let one = |i| all.get_Item(&VARIANT::from(i)).ok();
            (1..=n).filter_map(one).collect::<Vec<_>>()
        });
        (name.unwrap_or_default(), tasks, folders)
    };
    match tasks {
        Ok(tasks) => {
            for (i, t) in tasks {
                match t.and_then(|t| entry(&t)) {
                    Ok(e) => out.items.push(e),
                    Err(e) => out.errors.push(format!("{name} task {i}: {}", e.message())),
                }
            }
        }
        Err(e) => out.errors.push(format!("{name}: {}", e.message())),
    }
    if depth >= MAX_DEPTH {
        return;
    }
    match folders {
        Ok(all) => all.iter().for_each(|sub| folder(sub, depth + 1, out)),
        Err(e) => out
            .errors
            .push(format!("{name} subfolders: {}", e.message())),
    }
}

fn entry(
    t: &windows::Win32::System::TaskScheduler::IRegisteredTask,
) -> windows::core::Result<TaskEntry> {
    // SAFETY: calls on live COM objects; the out pointers are live locals.
    unsafe {
        let path = String::from_utf16_lossy(&t.Path()?);
        let actions = t.Definition()?.Actions()?;
        let mut count = 0i32;
        actions.Count(&mut count)?;
        let mut programs = Vec::new();
        let mut other_actions = 0;
        // Action collections are 1-based.
        for i in 1..=count {
            let a = actions.get_Item(i)?;
            let mut kind = TASK_ACTION_TYPE::default();
            a.Type(&mut kind)?;
            if kind == TASK_ACTION_EXEC {
                let exec: IExecAction = a.cast()?;
                let mut p = BSTR::new();
                exec.Path(&mut p)?;
                programs.push(String::from_utf16_lossy(&p));
            } else {
                other_actions += 1;
            }
        }
        Ok(TaskEntry {
            path,
            programs,
            other_actions,
        })
    }
}
