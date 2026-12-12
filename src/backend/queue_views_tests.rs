use super::*;
#[test]
fn demo_queue_preferences_load_save_and_retry_without_changing_existing_profile_fields() {
    use crate::queue_views::{Filters,Request,View};
    let mut profile=AccountProfile::demo();let before=profile.clone();let mut access=Access::demo_admin();
    access.user_id=crate::queue_views::DEMO_USER;
    execute_demo_account(&mut profile,AccountAction::LoadQueueViews{company_id:access.company_id}).unwrap();
    let source=profile.queue_views.clone().unwrap();
    let view=View{id:Uuid::new_v4(),company_id:access.company_id,name:"My active services".into(),
        filters:Filters::Services{query:"Fictional".into(),status:"active".into(),assignee:"mine".into()}};
    let request=Request::new(&source,vec![view],&access).unwrap();
    execute_demo_account(&mut profile,AccountAction::SaveQueueViews(request.clone())).unwrap();
    execute_demo_account(&mut profile,AccountAction::SaveQueueViews(request)).unwrap();
    assert_eq!(profile.queue_views.as_ref().unwrap().revision,1);
    profile.queue_views=None;assert!(profile==before);
}
