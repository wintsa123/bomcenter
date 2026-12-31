import { App, Button, Card, Form, Input, Spin } from 'antd';
import { useMutation, useQuery } from '@tanstack/react-query';
import { apiGet, apiPost, errorMessage } from '../api/client';

export function LoginGate({ children }: { children: React.ReactNode }) {
  const session = useQuery({
    queryKey: ['session'], retry: false, staleTime: Infinity,
    queryFn: async () => { await apiGet('auth/session'); return true; },
  });
  if (session.isPending) return <Spin fullscreen />;
  if (session.data) return children;
  return <main className="login-page">
    <Card style={{ width: 380, maxWidth: '100%' }} title={<><span className="app-brand-mark">BOM</span> 配件库</>}>
      <AccountForm login />
    </Card>
  </main>;
}

export function AccountForm({ login = false }) {
  const { message } = App.useApp();
  const submit = useMutation({
    mutationFn: (body: Record<string,string>) => apiPost(login ? 'auth/login' : 'auth/password', body),
    onSuccess: () => window.location.reload(),
    onError: e => message.error(errorMessage(e)),
  });
  return <Form layout="vertical" style={{maxWidth:360}} onFinish={values => submit.mutate(values)}>
    {login && <Form.Item label="用户名" name="username" rules={[{required:true,message:'请输入用户名'}]}>
      <Input autoComplete="username" autoFocus />
    </Form.Item>}
    <Form.Item label={login ? '密码' : '当前密码'} name="password" rules={[{required:true,message:'请输入密码'}]}>
      <Input.Password autoComplete="current-password" />
    </Form.Item>
    {!login && <Form.Item label="新密码" name="new_password" extra="修改后，所有设备需要重新登录。"
      rules={[{required:true,min:8,message:'请至少输入 8 个字符'}]}>
      <Input.Password autoComplete="new-password" />
    </Form.Item>}
    <Button block={login} type="primary" htmlType="submit" loading={submit.isPending}>{login ? '登录' : '修改密码并退出'}</Button>
  </Form>;
}

export function Logout() {
  const { message } = App.useApp();
  const logout = useMutation({
    mutationFn: () => apiPost('auth/logout'), onSuccess: () => window.location.reload(),
    onError: e => message.error(errorMessage(e)),
  });
  return <Button type="text" style={{marginLeft:'auto'}} onClick={()=>logout.mutate()} loading={logout.isPending}>退出登录</Button>;
}
