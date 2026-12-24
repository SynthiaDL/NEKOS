import { Button as Primitive } from '@kobalte/core/button'
import type { ComponentProps } from '@solidjs/web'
import { omit } from 'solid-js'
import { Icon, type IconName } from './Icon.tsx'
import styles from './Button.module.css'

type Props = Omit<ComponentProps<typeof Primitive<'button'>>, 'as'> & {
  variant?: 'outline' | 'quiet' | 'primary' | 'danger'
  size?: 'sm' | 'md'
}

export function Button(props: Props) {
  const rest = omit(props, 'class', 'variant', 'size')
  return <Primitive {...rest} class={[styles.button, props.class]}
    data-variant={props.variant ?? 'outline'} data-size={props.size ?? 'md'}/>
}

type IconProps = Omit<Props, 'children'> & { icon: IconName; 'aria-label': string }

export function IconButton(props: IconProps) {
  const rest = omit(props, 'icon', 'variant', 'class')
  return <Button {...rest} variant={props.variant ?? 'quiet'} class={[styles.icon, props.class]}>
    <Icon name={props.icon}/>
  </Button>
}
