//! WorkBuddy 官网授权登录：官网生成一次性请求，岛仔打开系统默认浏览器，
//! 随后轮询对应 state 的授权结果，成功后把会话存入系统凭据管理器。
//!
//! macOS 与 Windows 共用同一套 HTTP 流程，差异只在「打开默认浏览器」这一步，
//! 由 `child_process::open_browser` 统一封装。

use super::{Auth,Session,Snapshot,Failure,slot,query,save_session,with_transport_retry,api};
use serde_json::Value;
use std::{io::Read,sync::{Arc,atomic::{AtomicBool,Ordering}},time::{Duration,Instant}};

/// 官网地址：登录页与授权接口必须与它同源，防止把用户导向钓鱼页面。
const ORIGIN:&str="https://www.codebuddy.cn";

fn read(response:ureq::Response)->Result<Value,String>{
    serde_json::from_reader(response.into_reader().take(2*1024*1024)).map_err(|_|"官网登录响应无效".into())
}
fn response(value:Value)->Result<Value,String>{
    if value["code"].as_i64()!=Some(0){return Err("WorkBuddy 暂时无法创建登录请求，请稍后重试".into());}
    value.get("data").cloned().ok_or_else(||"官网未返回登录请求".into())
}
/// 校验登录地址确实是官网 /login 且携带服务端返回的 state，避免打开伪造链接。
fn login_request(value:Value)->Result<(String,String),String>{
    let data=response(value)?;
    let state=data["state"].as_str().filter(|s|!s.is_empty()).ok_or("官网未返回登录标识")?;
    let link=data["authUrl"].as_str().ok_or("官网未返回登录地址")?;
    let url=url::Url::parse(link).map_err(|_|"官网登录地址无效")?;
    if url.origin().ascii_serialization()!=ORIGIN || url.path()!="/login"
        || !url.query_pairs().any(|(k,v)|k=="state"&&v==state){
        return Err("官网登录地址与请求不匹配".into());
    }
    Ok((state.into(),link.into()))
}

/// 发起登录：申请 state → 打开默认浏览器 → 轮询授权结果。
pub(super) fn connect(expected:Option<&str>,cancel:Arc<AtomicBool>)->Result<(String,Snapshot),String>{
    let agent=super::super::http_agent();
    let value=read(agent.post(&format!("{ORIGIN}/v2/plugin/auth/state?platform=daozai"))
        .set("X-No-Authorization","true").set("X-No-User-Id","true").set("Content-Type","application/json")
        .send_string("{}").map_err(|_|"无法创建 WorkBuddy 登录请求")?)?;
    let (state,link)=login_request(value)?;
    crate::child_process::open_browser(&link)?;
    wait_for_login(&agent,&state,expected,cancel)
}

/// 最长等待 10 分钟，每 2 秒向官网查询一次授权是否完成。
pub(super) fn wait_for_login(agent:&ureq::Agent,state:&str,expected:Option<&str>,cancel:Arc<AtomicBool>)->Result<(String,Snapshot),String>{
    let mut poll=url::Url::parse(&format!("{ORIGIN}/v2/plugin/auth/token")).unwrap();
    poll.query_pairs_mut().append_pair("state",&state);
    let start=Instant::now();
    while start.elapsed()<Duration::from_secs(600){
        for _ in 0..20{
            if cancel.load(Ordering::Relaxed){return Err("已取消 WorkBuddy 登录".into());}
            std::thread::sleep(Duration::from_millis(100));
        }
        let result=agent.get(poll.as_str()).set("X-No-Authorization","true").call();
        let value:Value=match result{
            Ok(r)=>read(r)?,
            Err(ureq::Error::Status(400,r))=>read(r)?,
            Err(ureq::Error::Transport(_))=>continue,
            Err(_)=>return Err("WorkBuddy 登录请求已失效，请重新连接".into()),
        };
        // 11217 表示用户尚未在浏览器完成登录，继续轮询。
        if value["code"].as_i64()==Some(11217){continue;}
        let auth:Auth=serde_json::from_value(value["data"].clone()).map_err(|_|"官网未返回有效授权，请重新连接")?;
        if auth.access_token.is_empty(){return Err("官网登录授权为空，请重新连接".into());}
        let mut session=Session{origin:ORIGIN.into(),ua:String::new(),cookie:String::new(),auth:Some(auth)};
        let accounts=with_transport_retry(agent,ORIGIN,|agent|api(agent,&session,"/v2/plugin/accounts")).map_err(Failure::message)?;
        let list=accounts.pointer("/data/accounts").and_then(Value::as_array).ok_or("官网未返回账号列表")?;
        // 只接受个人账号；企业账号（OneId / enterpriseId）不属于本功能的支持范围。
        let personal=list.iter().filter(|a|a["enterpriseId"].as_str().unwrap_or_default().is_empty()&&a["isCurrentOneIdEnterprise"]!=true);
        let account=personal.filter(|a|a["uid"].as_str().is_some_and(|uid|expected.is_none_or(|id|slot(uid)==id))).next()
            .ok_or("请在官网登录原来绑定的个人账号后重试")?;
        let id=slot(account["uid"].as_str().ok_or("官网未返回账号标识")?);
        session.auth.as_mut().unwrap().uid=account["uid"].as_str().unwrap().into();
        let snapshot=query(agent,&session,&id).map_err(Failure::message)?;
        if cancel.load(Ordering::Relaxed){return Err("已取消 WorkBuddy 登录".into());}
        save_session(&id,&session)?;
        return Ok((id,snapshot));
    }
    Err("官网登录等待超时，请重新连接".into())
}

#[cfg(test)]
mod tests{
    use super::*;
    use serde_json::json;
    #[test]
    fn login_url_must_match_official_origin_and_state(){
        let make=|url|json!({"code":0,"data":{"state":"test","authUrl":url}});
        assert!(login_request(make("https://www.codebuddy.cn/login?state=test&platform=daozai")).is_ok());
        for url in ["https://example.com/login?state=test","https://www.codebuddy.cn/login?state=other","http://www.codebuddy.cn/login?state=test"]{
            assert!(login_request(make(url)).is_err());
        }
    }
}
